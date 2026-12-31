//! Compact geometry is derived after source validation, which always uses
//! the original polygons including their configured coastal buffer.
use super::{Path, Result, Section, SectionKind, Value, compound, json};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BinaryHeap},
    fs,
};
type P = (i32, i32);
type Ring = Vec<P>;
type Cell = Vec<(u16, bool, Vec<Ring>)>;
const S: i32 = 31250;
fn rd(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn sh(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap())
}
fn col(b: &[u8], i: usize) -> &[u8] {
    &b[rd(b, i * 4)..]
}
fn cell(g: &[u8], i: usize) -> Cell {
    let c = col(g, 0);
    let p = col(g, 1);
    let r = col(g, 2);
    let v = col(g, 3);
    let a = rd(c, i * 8);
    (a..a + sh(c, i * 8 + 4) as usize)
        .map(|j| {
            let t = rd(p, j * 12 + 4);
            (
                sh(p, j * 12),
                sh(p, j * 12 + 2) != 0,
                (t..t + sh(p, j * 12 + 8) as usize)
                    .map(|k| {
                        let q = rd(r, k * 8);
                        (q..q + sh(r, k * 8 + 4) as usize)
                            .map(|l| (sh(v, l * 4) as i16 as i32, sh(v, l * 4 + 2) as i16 as i32))
                            .collect()
                    })
                    .collect(),
            )
        })
        .collect()
}
fn cross(a: P, b: P, c: P) -> i64 {
    (b.0 - a.0) as i64 * (c.1 - a.1) as i64 - (b.1 - a.1) as i64 * (c.0 - a.0) as i64
}
fn edges(r: &Ring) -> impl Iterator<Item = (P, P)> + '_ {
    r.iter().copied().zip(r.iter().copied().cycle().skip(1))
}
fn area(r: &Ring) -> i64 {
    edges(r).map(|(a, b)| cross((0, 0), a, b)).sum()
}
fn hit(r: &Ring, q: P) -> bool {
    edges(r).fold(false, |h, (a, b)| {
        h ^ ((a.1 > q.1) != (b.1 > q.1) && cross(a, b, q).signum() == (b.1 - a.1).signum() as i64)
    })
}
fn loc(c: &Cell, q: P, margin: bool) -> i32 {
    for (m, f, rs) in c {
        if (!f || margin) && rs.iter().enumerate().all(|(i, r)| hit(r, q) == (i == 0)) {
            return *m as i32;
        }
    }
    -1
}
fn edge(a: P) -> bool {
    (0..=S).contains(&a.0)
        && (0..=S).contains(&a.1)
        && (a.0 == 0 || a.1 == 0 || a.0 == S || a.1 == S)
}
fn vw(c: &mut Cell, limit: i64, shared: bool) {
    let mut pts = vec![];
    let mut links = vec![];
    let mut count = vec![];
    let mut index = BTreeMap::<P, Vec<usize>>::new();
    for r in c.iter_mut().flat_map(|p| &mut p.2) {
        r.dedup();
        if r.first() == r.last() {
            r.pop();
        }
        let o = pts.len();
        let n = r.len();
        for (j, &p) in r.iter().enumerate() {
            if shared {
                index.entry(p).or_default().push(o + j);
            }
            pts.push(p);
            links.push((o + (j + n - 1) % n, o + (j + 1) % n, count.len()));
        }
        count.push(n);
    }
    let mut h = BinaryHeap::new();
    let add = |i: usize, l: &Vec<(usize, usize, usize)>, h: &mut BinaryHeap<_>| {
        let (a, b, _) = l[i];
        let v = cross(pts[a], pts[i], pts[b]).abs();
        if v <= limit && (!shared || !edge(pts[i])) {
            h.push(Reverse((v, i, a, b)))
        }
    };
    for i in 0..pts.len() {
        add(i, &links, &mut h)
    }
    while let Some(Reverse((_, i, x, y))) = h.pop() {
        if links[i].0 != x || links[i].1 != y {
            continue;
        }
        let single = [i];
        let ids = if shared {
            &index[&pts[i]][..]
        } else {
            &single[..]
        };
        if ids.len() > 2
            || ids.iter().any(|&j| {
                let (a, b, k) = links[j];
                count[k] <= 3
                    || a == usize::MAX
                    || !((pts[a], pts[b]) == (pts[x], pts[y])
                        || (pts[b], pts[a]) == (pts[x], pts[y]))
            })
        {
            continue;
        }
        if shared {
            let (a, b, d) = (pts[x], pts[i], pts[y]);
            if index
                .range((a.0.min(b.0).min(d.0), i32::MIN)..=(a.0.max(b.0).max(d.0), i32::MAX))
                .any(|(&v, js)| {
                    if v == a
                        || v == b
                        || v == d
                        || v.1 < a.1.min(b.1).min(d.1)
                        || v.1 > a.1.max(b.1).max(d.1)
                        || links[js[0]].0 == usize::MAX
                    {
                        return false;
                    }
                    let s = [cross(a, b, v), cross(b, d, v), cross(d, a, v)];
                    s.iter().all(|&e| e >= 0) || s.iter().all(|&e| e <= 0)
                })
            {
                continue;
            }
        }
        for &j in ids {
            let (a, b, k) = links[j];
            links[a].1 = b;
            links[b].0 = a;
            count[k] -= 1;
            links[j].0 = usize::MAX;
            add(a, &links, &mut h);
            add(b, &links, &mut h);
        }
    }
    let mut n = 0;
    for r in c.iter_mut().flat_map(|p| &mut p.2) {
        r.retain(|_| {
            n += 1;
            links[n - 1].0 != usize::MAX
        });
    }
}
fn var(b: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        b.push(n as u8 | 128);
        n >>= 7
    }
    b.push(n as u8)
}
fn put(b: &mut Vec<u8>, c: &Cell, scale: i32, org: P) -> Result<()> {
    var(b, c.len() * 2 + usize::from(scale == 1));
    for (m, _, rs) in c {
        var(b, *m as usize);
        var(b, rs.len());
        for r in rs {
            var(b, r.len());
            let mut last = (0, 0);
            for &(x, y) in r {
                if scale > 1 && edge((x, y)) {
                    if (x == 0 || x == S) && (y == 0 || y == S) {
                        b.push((x / S * 2 + y / S) as u8)
                    } else {
                        let (side, d) = if x == 0 {
                            (4, y)
                        } else if x == S {
                            (5, y)
                        } else if y == 0 {
                            (6, x)
                        } else {
                            (7, x)
                        };
                        b.push(side);
                        b.extend(u16::try_from(d)?.to_le_bytes())
                    }
                    continue;
                }
                let p = (
                    (x + org.0) / scale - org.0 / scale,
                    (y + org.1) / scale - org.1 / scale,
                );
                for (i, d) in [p.0 - last.0, p.1 - last.1].into_iter().enumerate() {
                    var(
                        b,
                        ((d << 1) ^ (d >> 31)) as usize + if i == 0 { 8 } else { 0 },
                    )
                }
                last = p;
            }
        }
    }
    Ok(())
}
fn bad(c: &Cell) -> bool {
    let mut e = vec![];
    for (_, _, rs) in c {
        for r in rs {
            if r.len() < 3 || area(r) == 0 {
                return true;
            }
            for (a, b) in edges(r) {
                e.push((a.min(b), a.max(b)))
            }
        }
    }
    e.sort_unstable();
    for (i, &(a, b)) in e.iter().enumerate() {
        for &(u, v) in &e[i + 1..] {
            if u.0 > b.0 {
                break;
            }
            if a == u || b == u || b == v {
                continue;
            }
            if (a < u && u < b && cross(a, b, u) == 0) || (u < b && b < v && cross(u, v, b) == 0) {
                return true;
            }
            if cross(a, b, u).signum() * cross(a, b, v).signum() < 0
                && cross(u, v, a).signum() * cross(u, v, b).signum() < 0
            {
                return true;
            }
        }
    }
    false
}
fn interior(r: &Ring) -> Option<P> {
    let n = r.len() as i32;
    let p = (
        r.iter().map(|p| p.0).sum::<i32>() / n,
        r.iter().map(|p| p.1).sum::<i32>() / n,
    );
    if hit(r, p) {
        return Some(p);
    }
    for (a, b) in edges(r) {
        let q = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
        for d in [(1, 1), (-1, -1), (1, -1), (-1, 1)] {
            let v = (q.0 + d.0, q.1 + d.1);
            if hit(r, v) {
                return Some(v);
            }
        }
    }
    None
}
fn node(c: &mut Cell) -> usize {
    let mut pts: Vec<_> = c
        .iter()
        .flat_map(|p| p.2.iter().flatten().copied())
        .collect();
    pts.sort_unstable();
    pts.dedup();
    let mut n = 0;
    for r in c.iter_mut().flat_map(|p| &mut p.2) {
        let mut tmp = Vec::with_capacity(r.len());
        for (a, b) in edges(r) {
            if a == b {
                continue;
            }
            tmp.push(a);
            let lo = pts.partition_point(|&p| p <= a.min(b));
            let hi = pts.partition_point(|&p| p < a.max(b));
            let k = tmp.len();
            tmp.extend(pts[lo..hi].iter().copied().filter(|&p| cross(a, b, p) == 0));
            n += tmp.len() - k;
            if b < a {
                tmp[k..].reverse()
            }
        }
        *r = tmp;
    }
    n
}

// Fixed seed and strata keep the small-fragment audit comparable across builds.
pub(super) fn convert(
    tmp: &Path,
    lat: &[i32],
    lon: &[i32],
    flags: &[u8],
    lg: &[u32],
    stats: &mut Value,
) -> Result<Vec<Section>> {
    let src1 = fs::read(tmp.join("GridL1"))?;
    let src2 = fs::read(tmp.join("GridL2"))?;
    let geom = fs::read(tmp.join("BoundaryGeom"))?;
    let (l1, l2, g) = (col(&src1, 0), col(&src2, 0), geom.as_slice());
    let tol = 10;
    let scale = 100;
    let mut offsets = vec![0u32];
    let mut suspect = vec![];
    let mut lost = 0usize;
    let mut origins = vec![(0, 0); rd(g, 32)];

    let mut prot = vec![vec![]; origins.len()];

    let mut seed = 78187493520u64;
    let mut rng = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    for i in 0..l1.len() / 4 {
        let t = rd(l1, 4 * i);
        if t >> 30 != 2 {
            continue;
        }
        for j in 0..256 {
            let u = rd(l2, 4 * ((t & 0x3fffffff) * 256 + j));
            if u >> 30 == 2 {
                origins[u & 0x3fffffff] = (
                    ((i % 640 * 16 + j % 16) as i32) * S,
                    ((i / 640 * 16 + j / 16) as i32) * S,
                )
            }
        }
    }
    let slot = |x: i32, y: i32| {
        let a = rd(l1, 4 * ((y / S / 16) * 640 + x / S / 16) as usize);
        if a >> 30 == 2 {
            rd(
                l2,
                4 * ((a & 0x3fffffff) * 256 + (y / S % 16 * 16 + x / S % 16) as usize),
            )
        } else {
            a
        }
    };

    for i in 0..flags.len() {
        if flags[i] & 14 == 0 {
            continue;
        }
        let x = lon[i] - 1220000000;
        let y = lat[i] - 200000000;
        if !(0..320000000).contains(&x) || !(0..260000000).contains(&y) {
            continue;
        }
        let a = slot(x, y);
        if a >> 30 == 2 {
            prot[a & 0x3fffffff].push((x % S, y % S))
        }
    }
    let pref = |m: i32| {
        usize::try_from(m)
            .ok()
            .and_then(|i| lg.get(i))
            .copied()
            .unwrap_or(0)
            / 10000
    };
    let mut sample = [0; 10];
    let mut out = vec![];
    let (mut retained, mut fallbacks, mut inserted) = (0usize, 0usize, 0usize);
    // Keep the deterministic stratified sampling sequence of the 10 m
    // reference. Only the interior probes of tiny fragments count as losses.

    for (i, &org) in origins.iter().enumerate() {
        let orig = cell(g, i);
        let mut c = orig.clone();
        c.retain(|p| !p.1);
        let mx = 0.011132 * ((20. + org.1 as f64 / 1e7).to_radians()).cos();
        let my = 0.0111;
        let lim = (2. * (tol * tol) as f64 / mx / my) as i64;
        let mut tests = Vec::new();
        if !c.is_empty() && rng() % 4 == 0 {
            let r = &c[rng() % c.len()].2[0];
            let j = rng() % r.len();
            let (a, b) = (r[j], r[(j + 1) % r.len()]);
            let (dx, dy) = ((b.0 - a.0) as f64 * mx, (b.1 - a.1) as f64 * my);
            let l = dx.hypot(dy);
            if l > 0.5 {
                let point = |d: f64| {
                    (
                        ((a.0 + b.0) as f64 / 2. - dy / l * d / mx).round() as i32,
                        ((a.1 + b.1) as f64 / 2. + dx / l * d / my).round() as i32,
                    )
                };
                let valid = |p: P| p.0 > 0 && p.0 < S && p.1 > 0 && p.1 < S;
                let (u, v) = (point(0.15), point(-0.15));
                if valid(u) && valid(v) {
                    let (m, n) = (loc(&orig, u, false), loc(&orig, v, false));
                    if m != n {
                        let coast = m < 0 || n < 0;
                        let band = if coast { 0 } else { rng() % 3 };
                        let k = if coast {
                            8
                        } else {
                            2 + band + if pref(m) != pref(n) { 3 } else { 0 }
                        };
                        let d = [0., 25., 50.][band]
                            + (rng() % 1000) as f64 / 1000. * [25., 25., 50.][band];
                        let p = point(if rng() % 2 == 0 { d } else { -d });
                        if sample[k] < [0, 0, 4400, 4400, 4400, 2400, 2400, 2400, 7000, 3000][k]
                            && valid(p)
                            && (!coast || loc(&orig, if m < 0 { u } else { v }, true) >= 0)
                        {
                            sample[k] += 1;
                            tests.push((k, p));
                        }
                    }
                }
            }
        }
        let base = c.clone();

        for (j, (_, _, rs)) in base.iter().enumerate() {
            let r = &rs[0];
            let a = area(r).abs() as f64 * mx * my / 2.;
            if rs.len() == 1
                && a < 400.
                && r.iter().all(|&p| !edge(p))
                && !prot[i].iter().any(|&p| hit(r, p))
                && !base
                    .iter()
                    .enumerate()
                    .any(|(k, p)| k != j && p.2.iter().flatten().any(|q| r.contains(q)))
            {
                if let Some(q) = interior(r) {
                    if sample[9] < 3000 && rng() % 4 == 0 {
                        sample[9] += 1;
                        tests.push((9, q));
                    }
                }
            }
        }
        inserted += node(&mut c);
        let noded = c.clone();
        vw(&mut c, lim, true);
        let mut exact = false;
        let mut snapped = BTreeMap::new();
        for (j, p) in c.iter_mut().enumerate() {
            for (k, r) in p.2.iter_mut().enumerate() {
                let old = &base[j].2[k];
                let snap = |x: i32, o: i32| ((x + o + scale / 2) / scale) * scale - o;
                for v in r.iter_mut() {
                    let old = *v;
                    if edge(old) {
                        snapped.insert(old, old);
                        continue;
                    }
                    *v = (snap(v.0, org.0), snap(v.1, org.1));
                    if v.0 <= 0
                        || v.0 >= S
                        || v.1 <= 0
                        || v.1 >= S
                        || snapped.insert(*v, old).is_some_and(|x| x != old)
                    {
                        exact = true
                    }
                }
                r.dedup();
                if r.first() == r.last() {
                    r.pop();
                }
                if r.len() < 3 || area(r) == 0 || area(r).signum() != area(old).signum() {
                    if base.len() > 1 {
                        exact = true
                    }
                    retained += 1;
                    let mut a = snap(old.iter().map(|p| p.0).min().unwrap(), org.0);
                    let b = snap(old.iter().map(|p| p.0).max().unwrap(), org.0);
                    let mut d = snap(old.iter().map(|p| p.1).min().unwrap(), org.1);
                    let e = snap(old.iter().map(|p| p.1).max().unwrap(), org.1);
                    if a == b {
                        a -= scale
                    }
                    if d == e {
                        d -= scale
                    }
                    if a <= 0 || b >= S || d <= 0 || e >= S {
                        exact = true;
                    }
                    *r = vec![(a, d), (b, d), (b, e), (a, e)];
                    if area(old) < 0 {
                        r.reverse()
                    }
                    if base[j].2.len() > 1
                        || old.iter().any(|&p| edge(p))
                        || base
                            .iter()
                            .enumerate()
                            .any(|(l, b)| l != j && b.2.iter().flatten().any(|q| old.contains(q)))
                    {
                        exact = true
                    }
                }
            }
        }
        if c.iter()
            .any(|p| p.2.iter().skip(1).any(|r| !hit(&p.2[0], r[0])))
        {
            exact = true
        }
        if bad(&c) {
            exact = true
        }
        if exact {
            fallbacks += 1;
            c = noded
        }

        if bad(&c) {
            suspect.push(i)
        }
        for (kind, p) in tests {
            if kind == 9 && loc(&c, p, false) < 0 {
                lost += 1
            }
        }
        put(&mut out, &c, if exact { 1 } else { scale }, org)?;
        offsets.push(out.len().try_into()?);
    }
    stats["compact"] = json!({"degenerate_retained":retained,"precision_fallback_cells":fallbacks,"source_conflict_cells":suspect,"inserted_vertices":inserted,"small_fragment_samples":sample[9],"small_fragment_losses":lost});
    let work = tmp.join("compact");
    fs::create_dir(&work)?;
    Ok(vec![
        Section::save(
            &work,
            SectionKind::BoundaryGeom,
            &compound(&[super::col(&offsets), super::col(&out)])?,
        )?,
        Section::save(&work, SectionKind::GridL1, &grid(l1)?)?,
        Section::save(&work, SectionKind::GridL2, &grid(l2)?)?,
    ])
}
fn grid(src: &[u8]) -> Result<Vec<u8>> {
    let mut ids = Vec::new();
    let mut next = 0;
    for j in 0..src.len() / 4 {
        let x = rd(src, j * 4);
        let id = match x >> 30 {
            0 => 0,
            1 if x & (1 << 29) != 0 => 0,
            1 if x as u16 == u16::MAX => 2,
            1 => (x as u16).checked_add(3).ok_or("municipality index")?,
            2 if x & 0x3fffffff == next => {
                next += 1;
                1
            }
            _ => return Err("invalid grid order".into()),
        };
        ids.push(id)
    }
    let rank = super::rank(ids.iter().map(|&v| v == 1));
    compound(&[super::col(&ids), super::col(&rank)])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_vertex_and_tile_precision() {
        let mut cell = vec![
            (
                0,
                false,
                vec![vec![(0, 123), (5000, 123), (5000, 10123), (0, 10123)]],
            ),
            (
                1,
                false,
                vec![vec![(5000, 10123), (5000, 5123), (5000, 123), (9000, 5123)]],
            ),
        ];
        assert_eq!(node(&mut cell), 1);
        assert_eq!(cell[0].2[0][2], (5000, 5123));
        vw(&mut cell, 10000000, true);
        for p in &cell[0].2[0] {
            if p.0 == 5000 {
                assert!(cell[1].2[0].contains(p))
            }
        }
        let small = vec![(0, false, vec![vec![(0, 123), (2, 123), (0, 124)]])];
        let mut data = vec![];
        put(&mut data, &small, 1, (0, 0)).unwrap();
        let mut decoded = vec![];
        jgeocode_format::boundary::scan(&data, (0, 0), 1, None, Some(&mut decoded)).unwrap();
        assert_eq!(decoded[0].1, small[0].2)
    }
}
