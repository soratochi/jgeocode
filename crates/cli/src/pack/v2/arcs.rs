//! Only reversed edge pairs belonging to different municipalities share
//! an arc. Even codes introduce a path and odd codes refer backwards.
use super::*;
use jgeocode_format::{
    L1_COLS, L1_ROWS, L2_STEP_E7 as S,
    boundary::{self, Cell, Point as P},
};
type Data = Vec<(P, bool, Cell)>;
const LIMIT: usize = 8_000_000;
fn put(b: &mut B, n: usize) {
    emit(b, n as u32)
}
fn plus(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn edges(r: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    r.iter().copied().zip(r.iter().copied().cycle().skip(1))
}
#[derive(Clone, Copy)]
struct E {
    a: P,
    b: P,
    m: u16,
    cell: u32,
    next: u32,
}
fn gather(d: &Data) -> (Vec<E>, Vec<usize>) {
    let mut es = Vec::with_capacity(
        d.iter()
            .flat_map(|(_, _, c)| c)
            .flat_map(|(_, rs)| rs)
            .map(Vec::len)
            .sum(),
    );
    for (i, (o, _, c)) in d.iter().enumerate() {
        for (m, rs) in c {
            for r in rs {
                let base = es.len();
                for (j, (a, b)) in edges(r).enumerate() {
                    es.push(E {
                        a: plus(a, *o),
                        b: plus(b, *o),
                        m: *m,
                        cell: i as u32,
                        next: (base + (j + 1) % r.len()) as u32,
                    })
                }
            }
        }
    }
    let mut ix: Vec<_> = (0..es.len()).collect();
    ix.sort_unstable_by_key(|&i| {
        let e = es[i];
        (e.a.min(e.b), e.a.max(e.b), i)
    });
    let mut mate = vec![usize::MAX; es.len()];
    let mut n = 0;
    while n < ix.len() {
        let j = ix[n];
        let a = es[j];
        let mut l = n + 1;
        while l < ix.len() {
            let b = es[ix[l]];
            if a.a.min(a.b) != b.a.min(b.b) || a.a.max(a.b) != b.a.max(b.b) {
                break;
            }
            l += 1
        }
        if l == n + 2 {
            let k = ix[n + 1];
            let b = es[k];
            if a.a == b.b && a.b == b.a && a.m != b.m {
                mate[j] = k;
                mate[k] = j
            }
        }
        n = l
    }
    (es, mate)
}
fn uv(a: P, o: P) -> P {
    (
        (a.0 + 50).div_euclid(100) - o.0 / 100,
        (a.1 + 50).div_euclid(100) - o.1 / 100,
    )
}
fn writepoint(b: &mut [B], pt: P, o: P, last: &mut P) {
    let (x, y) = sub(pt, o);
    if (0..=S).contains(&x) && (0..=S).contains(&y) && (x == 0 || x == S || y == 0 || y == S) {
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
        b[5].push(tag);
        if tag >= 4 {
            b[6].push(d as u8);
            b[7].push((d >> 8) as u8)
        }
    } else {
        let t = uv(pt, o);
        let (dx, dy) = sub(t, *last);
        *last = t;
        let residual = (pt.0.rem_euclid(100) != 0) || (pt.1.rem_euclid(100) != 0);
        b[5].push(if residual { 9 } else { 8 });
        if residual {
            b[10].push((pt.0.rem_euclid(100)) as u8);
            b[10].push((pt.1.rem_euclid(100)) as u8)
        }
        put(&mut b[8], zz(dx));
        put(&mut b[9], zz(dy))
    }
}

fn encode(d: &Data) -> Result<B> {
    let (es, mate) = gather(d);
    let mut b = vec![B::new(); 12];
    let mut aid = vec![0usize; es.len()];
    let mut arcs = 0usize;
    let mut refs = 0usize;
    let mut start = 0;
    let mut lastm = 0;
    for (o, exact, c) in d {
        b[11].push(*exact as u8);
        put(&mut b[0], c.len());
        for (m, rs) in c {
            put(&mut b[1], zz(*m as i32 - lastm));
            lastm = *m as i32;
            put(&mut b[2], rs.len());
            for r in rs {
                let end = start + r.len();
                let mut j = start;
                let mut chunks = vec![];
                while j < end {
                    let other = mate[j];
                    let mut k = j + 1;
                    while k < end
                        && if other == usize::MAX {
                            mate[k] == usize::MAX
                        } else {
                            mate[k] != usize::MAX
                                && mate[k] + 1 == mate[k - 1]
                                && es[mate[k]].next as usize == mate[k - 1]
                                && es[mate[k]].cell == es[other].cell
                        }
                    {
                        k += 1
                    }
                    chunks.push((j, k, other));
                    j = k;
                }
                put(&mut b[3], chunks.len());
                let mut last = (0, 0);
                for (j, k, mate) in chunks {
                    refs += 1;
                    if mate < j {
                        let idx = aid[mate];
                        require(idx > 0 && idx <= arcs)?;
                        put(&mut b[4], 2 * (arcs - idx) + 1)
                    } else {
                        arcs += 1;
                        aid[j..k].fill(arcs);
                        put(&mut b[4], (k - j) * 2);
                        if j == start {
                            writepoint(&mut b, es[j].a, *o, &mut last)
                        }
                        for (t, e) in es.iter().enumerate().take(k).skip(j) {
                            if t + 1 != end {
                                writepoint(&mut b, e.b, *o, &mut last)
                            }
                        }
                    }
                }
                start = end;
            }
        }
    }

    let mut out = vec![];
    for n in [arcs, refs, b[5].len(), es.len()] {
        write(&mut out, n)
    }
    out.extend(join(b));
    Ok(out)
}

impl Columns<'_> {
    fn point(&mut self, o: P, last: &mut P) -> Result<P> {
        let tag = self.byte(5)?;
        if tag < 4 {
            return Ok(plus(o, (tag / 2 * S, tag % 2 * S)));
        }
        if tag < 8 {
            let d = self.byte(6)? + 256 * self.byte(7)?;
            require(d <= S)?;
            return Ok(plus(
                o,
                match tag {
                    4 => (0, d),
                    5 => (S, d),
                    6 => (d, 0),
                    _ => (d, S),
                },
            ));
        }
        require(tag <= 9)?;
        let mut axis = |i, z: i32| -> Result<i32> {
            let v = z.checked_add(un(self.v(i)?)).ok_or(BAD)?;
            require((-4..=317).contains(&v))?;
            Ok(v)
        };
        *last = (axis(8, last.0)?, axis(9, last.1)?);
        let mut residual = || -> Result<i32> {
            if tag == 8 {
                return Ok(0);
            }
            let v = self.byte(10)?;
            require(v < 100)?;
            Ok(if v >= 50 { v - 100 } else { v })
        };
        Ok((
            (last.0 + o.0 / 100) * 100 + residual()?,
            (last.1 + o.1 / 100) * 100 + residual()?,
        ))
    }
}
fn decode(origins: Vec<P>, mut b: &[u8], size: usize) -> Result<B> {
    let h = take(&mut b, 16)?;
    let arcs = word(h, 0)?;
    let refs = word(h, 4)?;
    let stored = word(h, 8)?;
    let vertices = word(h, 12)?;
    require(
        arcs <= refs
            && refs <= vertices
            && stored <= vertices
            && vertices <= LIMIT
            && vertices <= size,
    )?;
    let mut r = Columns::new(b, 12)?;
    require(r.0[5].len() == stored && r.0[11].len() == origins.len())?;
    let mut paths: Vec<(usize, usize)> = vec![];
    let mut bank = vec![];
    let mut m = 0i32;
    let mut used = 0;
    let mut total = 0;
    let mut offsets = vec![0u32];
    let mut out = vec![];
    for o in origins {
        let exact = r.v(11)?;
        require(exact <= 1)?;
        let mut c = vec![];
        let polys = r.v(0)?;
        require(polys <= 65535)?;
        for _ in 0..polys {
            m = m.checked_add(un(r.v(1)?)).ok_or(BAD)?;
            let id = u16::try_from(m)?;
            let nr = r.v(2)?;
            require((1..=65535).contains(&nr))?;
            let mut rs = vec![];
            for _ in 0..nr {
                let mut points = vec![];
                let mut last = (0, 0);
                let n = r.v(3)?;
                require(n > 0 && n <= refs - used)?;
                used += n;
                for i in 0..n {
                    let tag = r.v(4)?;
                    if tag % 2 == 1 {
                        let ix = paths.len().checked_sub(1 + tag / 2).ok_or(BAD)?;
                        let (s, e) = paths[ix];
                        let path = &bank[s..e];
                        require(i == 0 || points.last() == path.last())?;
                        require(path.len() - 1 <= vertices - total)?;
                        total += path.len() - 1;
                        points.extend(path.iter().rev().skip(usize::from(i > 0)).copied());
                    } else {
                        let len = tag / 2;
                        require(len > 0 && len <= vertices - total && paths.len() < arcs)?;
                        total += len;
                        if i == 0 {
                            points.push(r.point(o, &mut last)?)
                        }
                        let start = points.len() - 1;
                        for j in 0..len {
                            let v = if i + 1 == n && j + 1 == len {
                                points[0]
                            } else {
                                r.point(o, &mut last)?
                            };
                            points.push(v)
                        }
                        let begin = bank.len();
                        bank.extend_from_slice(&points[start..]);
                        paths.push((begin, bank.len()));
                    }
                    require(points.len() <= 65536)?;
                }
                require(points.len() >= 4 && points.first() == points.last())?;
                points.pop();
                for p in &mut points {
                    *p = sub(*p, o);
                    require((-250..=31500).contains(&p.0) && (-250..=31500).contains(&p.1))?
                }
                rs.push(points)
            }
            c.push((id, rs))
        }
        boundary::encode(&mut out, &c, exact == 1, o)?;
        require(out.len() <= size)?;
        offsets.push(out.len() as u32);
    }
    r.finish()?;
    require(used == refs && total == vertices && paths.len() == arcs)?;
    let start = (64 + 4 * offsets.len()).next_multiple_of(64);
    require(start + out.len() == size)?;
    let mut v = vec![0; 64];
    for (i, x) in [(0, 64), (4, start), (32, offsets.len()), (36, out.len())] {
        v[i..i + 4].copy_from_slice(&(x as u32).to_le_bytes())
    }
    v.extend(bytemuck::cast_slice::<u32, u8>(&offsets));
    v.resize(start, 0);
    v.extend(out);
    Ok(v)
}
pub(super) fn convert(raw: &Raw, b: &[u8], size: usize, pack: bool) -> Result<B> {
    let l1 = column::<u16>(raw.section(GridL1)?, 0)?;
    let l2 = column::<u16>(raw.section(GridL2)?, 0)?;
    require(
        l1.len() == L1_ROWS * L1_COLS && l2.len() == 256 * l1.iter().filter(|&&x| x == 1).count(),
    )?;
    let mut origins = vec![];
    for ((i, _), block) in l1
        .iter()
        .enumerate()
        .filter(|&(_, v)| *v == 1)
        .zip(l2.chunks_exact(256))
    {
        for (j, &v) in block.iter().enumerate() {
            if v == 1 {
                require(origins.len() < 600_000)?;
                origins.push((
                    ((i % L1_COLS * 16 + j % 16) as i32) * S,
                    ((i / L1_COLS * 16 + j / 16) as i32) * S,
                ))
            }
        }
    }
    if !pack {
        return decode(origins, b, size);
    }
    let offsets = column::<u32>(b, 0)?;
    let data = column::<u8>(b, 1)?;
    let mut d = vec![];
    let mut n = 0;
    for (i, o) in origins.into_iter().enumerate() {
        let row = boundary::cell(&offsets, &data, i)?;
        require(row.len() <= 4 << 20)?;
        let mut c = vec![];
        boundary::scan(row, o, 65535, None, Some(&mut c))?;
        n += c.iter().flat_map(|(_, rs)| rs).map(Vec::len).sum::<usize>();
        require(n <= LIMIT)?;
        d.push((o, row[0] & 1 == 1, c))
    }
    encode(&d)
}
