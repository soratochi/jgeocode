//! Raw v2 cells. Coordinates on tile edges retain E7 precision.
//! Interior points are grid deltas unless the exact-cell bit is set.
use super::{
    HeaderError::{self, Bounds, InvalidIndex},
    L2_STEP_E7 as S,
    compact::{emit, var},
};
type R<T> = Result<T, HeaderError>;
pub type Point = (i32, i32);
pub type Cell = Vec<(u16, Vec<Vec<Point>>)>;
fn delta(n: u32) -> i32 {
    ((n >> 1) as i32) ^ -((n & 1) as i32)
}
fn next(b: &[u8], p: &mut usize, last: &mut Point, step: i32, org: Point) -> R<Point> {
    let a = var(b, p)?;
    if a < 4 {
        return Ok(((a / 2) as i32 * S, (a % 2) as i32 * S));
    }
    if a < 8 {
        let t = b.get(*p..).and_then(|s| s.get(..2)).ok_or(Bounds)?;
        *p += 2;
        let z = u16::from_le_bytes(t.try_into().map_err(|_| Bounds)?) as i32;
        if z > S {
            return Err(Bounds);
        }
        return Ok(match a {
            4 => (0, z),
            5 => (S, z),
            6 => (z, 0),
            _ => (z, S),
        });
    }
    last.0 = last.0.checked_add(delta(a - 8)).ok_or(Bounds)?;
    last.1 = last.1.checked_add(delta(var(b, p)?)).ok_or(Bounds)?;
    let coord = |v: i32, o: i32| {
        v.checked_mul(step)
            .and_then(|x| x.checked_sub(o % step))
            .filter(|x| (-250..=31500).contains(x))
            .ok_or(Bounds)
    };
    Ok((coord(last.0, org.0)?, coord(last.1, org.1)?))
}
pub fn cell<'a>(offsets: &[u32], bytes: &'a [u8], i: usize) -> R<&'a [u8]> {
    let mut it = offsets.get(i..).ok_or(Bounds)?.iter();
    let start = *it.next().ok_or(Bounds)?;
    let end = *it.next().ok_or(Bounds)?;
    bytes.get(start as usize..end as usize).ok_or(Bounds)
}
/// Validate or run a winding parity query while decoding a single cell.
/// A collector is used only by the offline package writer.
pub fn scan(
    b: &[u8],
    origin: Point,
    limit: usize,
    query: Option<Point>,
    mut collect: Option<&mut Cell>,
) -> R<Option<u16>> {
    let mut p = 0;
    let code = var(b, &mut p)?;
    let step = if code & 1 == 1 { 1 } else { 100 };
    if code / 2 > 65535 {
        return Err(Bounds);
    }
    for _ in 0..code / 2 {
        let id = u16::try_from(var(b, &mut p)?).map_err(|_| Bounds)?;
        let rings = var(b, &mut p)?;
        if (id != u16::MAX && id as usize >= limit) || !(1..=65535).contains(&rings) {
            return Err(InvalidIndex);
        }
        let mut result = true;
        if let Some(c) = collect.as_mut() {
            c.push((id, Vec::new()))
        }
        for i in 0..rings {
            let n = var(b, &mut p)?;
            if !(3..=65535).contains(&n) {
                return Err(InvalidIndex);
            }
            let mut last = (0, 0);
            let mut inside = false;
            let first = next(b, &mut p, &mut last, step, origin)?;
            let mut prev = first;
            let mut points = if let Some(c) = collect.as_mut() {
                let rs = &mut c.last_mut().ok_or(Bounds)?.1;
                rs.push(vec![first]);
                rs.last_mut()
            } else {
                None
            };
            for j in 1..=n {
                let v = if j == n {
                    first
                } else {
                    let v = next(b, &mut p, &mut last, step, origin)?;
                    if let Some(r) = points.as_mut() {
                        r.push(v)
                    }
                    v
                };
                if let Some((x, y)) = query {
                    let (ax, ay) = prev;
                    let (bx, by) = v;
                    if (ay > y) != (by > y) {
                        let cross = i64::from(bx - ax) * (i64::from(y) - i64::from(ay))
                            - i64::from(by - ay) * (i64::from(x) - i64::from(ax));
                        if by > ay && cross > 0 || by < ay && cross < 0 {
                            inside = !inside
                        }
                    }
                }
                prev = v
            }
            result &= inside == (i == 0)
        }
        if query.is_some() && result {
            return Ok(Some(id));
        }
    }
    if p != b.len() {
        return Err(InvalidIndex);
    }
    Ok(None)
}
pub fn encode(out: &mut Vec<u8>, c: &Cell, exact: bool, org: Point) -> R<()> {
    let step = if exact { 1 } else { 100 };
    emit(out, (c.len() as u32) * 2 + u32::from(exact));
    for (id, rs) in c {
        emit(out, (*id).into());
        emit(out, rs.len() as u32);
        for r in rs {
            emit(out, r.len() as u32);
            let mut last = (0i32, 0i32);
            for &(x, y) in r {
                if !exact
                    && (0..=S).contains(&x)
                    && (0..=S).contains(&y)
                    && (x == 0 || x == S || y == 0 || y == S)
                {
                    let (tag, d) = match (x, y) {
                        (0, 0) => (0, 0),
                        (0, S) => (1, 0),
                        (S, 0) => (2, 0),
                        (S, S) => (3, 0),
                        (0, _) => (4, y),
                        (S, _) => (5, y),
                        (_, 0) => (6, x),
                        _ => (7, x),
                    };
                    out.push(tag);
                    if tag >= 4 {
                        out.extend(u16::try_from(d).map_err(|_| Bounds)?.to_le_bytes())
                    }
                    continue;
                }
                let a = (x + org.0 % step, y + org.1 % step);
                if a.0 % step != 0 || a.1 % step != 0 {
                    return Err(InvalidIndex);
                }
                let cur = (a.0 / step, a.1 / step);
                for (i, d) in [cur.0 - last.0, cur.1 - last.1].into_iter().enumerate() {
                    emit(
                        out,
                        ((d << 1) ^ (d >> 31)) as u32 + if i == 0 { 8 } else { 0 },
                    )
                }
                last = cur;
            }
        }
    }
    Ok(())
}
