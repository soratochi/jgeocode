use super::{spatial::*, *};
use ReverseStatus::*;
use ReverseWarningFlags as W;

#[test]
fn shared_edge_has_one_owner() {
    let make = |x, y| VertexI16 { dx_e7: x, dy_e7: y };
    let lo = make(0, 0);
    let hi = make(31250, 31250);
    let left = [lo, hi, make(0, 31250)];
    let right = [lo, make(31250, 0), hi];
    for x in 1..31250 {
        assert_ne!(
            point_in_ring_i64(&left, x, x),
            point_in_ring_i64(&right, x, x)
        );
    }
}
type R<T> = Result<T, HeaderError>;
fn point_in_ring_i64(v: &[VertexI16], x: i64, y: i64) -> bool {
    let mut inside = false;
    for (a, b) in v.iter().zip(v.iter().cycle().skip(1)) {
        let (ax, ay, bx, by) = (
            a.dx_e7 as i64,
            a.dy_e7 as i64,
            b.dx_e7 as i64,
            b.dy_e7 as i64,
        );
        if (ay > y) != (by > y) {
            let cross = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
            if (by > ay && cross > 0) || (by < ay && cross < 0) {
                inside = !inside
            }
        }
    }
    inside
}
struct Search {
    y: i32,
    x: i32,
    ky: f64,
    kx: f64,
    wide: bool,
    limit: f64,
    best: Option<RevPoint>,
}
impl Search {
    fn new(lat: f64, lon: f64, r: f32) -> Self {
        let phi = lat.to_radians();
        let e = 0.00669438002290;
        let d = 1. - e * phi.sin().powi(2);
        let scale = 6378137. * 1e-7f64.to_radians() / d.sqrt();
        Self {
            y: (lat * 1e7).round() as i32,
            x: (lon * 1e7).round() as i32,
            ky: scale * (1. - e) / d,
            kx: scale * phi.cos(),
            wide: r > 10000.,
            limit: (r as f64).powi(2),
            best: None,
        }
    }
    fn distance(&self, y: i32, x: i32, kx: f64) -> f64 {
        ((y as f64 - self.y as f64) * self.ky).powi(2) + ((x as f64 - self.x as f64) * kx).powi(2)
    }
    fn consider(&mut self, p: RevPoint) {
        let d = self.distance(p.lat_e7, p.lon_e7, self.kx);
        if d < self.limit
            || d == self.limit && self.best.is_none_or(|b| priority(&p) < priority(&b))
        {
            self.limit = d;
            self.best = Some(p)
        }
    }
    fn town(&mut self, v: &View<'_>, t: usize, coincident: &mut bool) -> R<()> {
        let f = *at(v.flags, t)? & 14;
        if f == 0 {
            return Ok(());
        }
        let before = self.best;
        let candidate = RevPoint {
            lat_e7: v.coord(t).ok_or(Bounds)?.lat_e7,
            lon_e7: v.coord(t).ok_or(Bounds)?.lon_e7,
            level_and_flags: 3 | (f << 2),
            ref_id: t as u32,
            ..Default::default()
        };
        self.consider(candidate);
        if let Some(old) = before {
            if old.lat_e7 == candidate.lat_e7 && old.lon_e7 == candidate.lon_e7 {
                *coincident = true
            } else if self.best.is_some_and(|p| p.ref_id == candidate.ref_id) {
                *coincident = false
            }
        }
        Ok(())
    }
    fn tree(&mut self, s: &Spatial<'_>, idx: &RevMuniIndex) -> R<()> {
        if idx.tree_height as usize > MAX_RTREE_HEIGHT {
            return Err(InvalidIndex);
        }
        if idx.point_count == 0 {
            return Ok(());
        }
        if idx.tree_height == 0 {
            return Err(InvalidIndex);
        }
        // One sorted sibling list per level, nearest child at the back.
        type Queue = arrayvec::ArrayVec<(f64, u32), 16>;
        let mut stack = arrayvec::ArrayVec::<Queue, MAX_RTREE_HEIGHT>::new();
        let mut root = Queue::new();
        root.push((0., idx.root_node));
        stack.try_push(root).map_err(|_| Bounds)?;
        while !stack.is_empty() {
            let height = idx.tree_height as usize + 1 - stack.len();
            let Some((lower, id)) = stack.last_mut().and_then(|q| q.pop()) else {
                stack.pop();
                continue;
            };
            // Equality can still improve the level / ref_id tie-break.
            if lower > self.limit {
                continue;
            }
            let n = at(s.nodes, id as usize)?;
            if !(1..=16).contains(&n.child_count)
                || n.is_leaf != u8::from(height == 1)
                || n.min_lat_e7 > n.max_lat_e7
                || n.min_lon_e7 > n.max_lon_e7
            {
                return Err(InvalidIndex);
            }
            if height == 1 {
                for &p in span(s.points, n.child_start, n.child_count).ok_or(Bounds)? {
                    self.consider(p)
                }
                continue;
            }
            let mut children = Queue::new();
            for offset in 0..n.child_count {
                let next = n.child_start.checked_add(offset.into()).ok_or(Bounds)?;
                let c = at(s.nodes, next as usize)?;
                if c.min_lat_e7 > c.max_lat_e7 || c.min_lon_e7 > c.max_lon_e7 {
                    return Err(InvalidIndex);
                }
                let kx = if self.wide {
                    self.kx.min(
                        6378137.
                            * 1e-7f64.to_radians()
                            * (c.max_lat_e7 as f64 * 1e-7).to_radians().cos().abs(),
                    )
                } else {
                    self.kx
                };
                let min_dist2 = self.distance(
                    self.y.clamp(c.min_lat_e7, c.max_lat_e7),
                    self.x.clamp(c.min_lon_e7, c.max_lon_e7),
                    kx,
                );
                if min_dist2 <= self.limit {
                    let pos = children.partition_point(|&(d, _)| d > min_dist2);
                    children
                        .try_insert(pos, (min_dist2, next))
                        .map_err(|_| Bounds)?;
                }
            }
            if !children.is_empty() {
                stack.try_push(children).map_err(|_| Bounds)?;
            }
        }
        Ok(())
    }
    fn locate(&self, s: &Spatial<'_>, margin: bool, w: &mut W) -> R<Option<u16>> {
        let x = self.x - LON_MIN_E7;
        let y = self.y - LAT_MIN_E7;
        let mut c =
            s.l1.get((y / L1_STEP_E7) as usize * L1_COLS + (x / L1_STEP_E7) as usize)?;
        if c & TAG_MASK == TAG_MIXED {
            let sub = (y / L2_STEP_E7 % 16) * 16 + x / L2_STEP_E7 % 16;
            c = s.l2.get(
                ((c & !TAG_MASK) as usize)
                    .checked_mul(256)
                    .and_then(|i| i.checked_add(sub as usize))
                    .ok_or(Bounds)?,
            )?;
        }
        match c & TAG_MASK {
            TAG_SEA => Ok(None),
            TAG_INLAND => {
                if c & CELL_FLAG_MARGIN != 0 {
                    if !margin {
                        return Ok(None);
                    }
                    *w |= W::COASTAL_MARGIN_HIT
                }
                Ok(Some(c as u16))
            }
            TAG_MIXED => {
                if let Some((offsets, bytes)) = s.compact {
                    let q = (x % L2_STEP_E7, y % L2_STEP_E7);
                    let hit = boundary::scan(
                        boundary::cell(offsets, bytes, (c & !TAG_MASK) as usize)?,
                        (x - q.0, y - q.1),
                        usize::MAX,
                        Some(q),
                        None,
                    )?;
                    if hit.is_some() {
                        *w |= W::BOUNDARY_POLYGON_EVALUATED
                    }
                    return Ok(hit);
                }
                let cell = at(s.cells, (c & !TAG_MASK) as usize)?;
                for p in span(s.polys, cell.poly_offset, cell.poly_count).ok_or(Bounds)? {
                    if p.flags != 0 && !margin {
                        continue;
                    }
                    let mut hit = true;
                    for r in span(s.rings, p.ring_offset, p.ring_count).ok_or(Bounds)? {
                        let vs = span(s.vertices, r.vertex_offset, r.vertex_count).ok_or(Bounds)?;
                        if point_in_ring_i64(vs, (x % L2_STEP_E7).into(), (y % L2_STEP_E7).into())
                            == (r.is_hole != 0)
                        {
                            hit = false;
                            break;
                        }
                    }
                    if hit && p.ring_count > 0 {
                        *w |= W::BOUNDARY_POLYGON_EVALUATED;
                        if p.flags != 0 {
                            *w |= W::COASTAL_MARGIN_HIT
                        }
                        return Ok(Some(p.muni_idx));
                    }
                }
                Ok(None)
            }
            _ => Err(InvalidIndex),
        }
    }
}
impl Dict<'_> {
    pub fn try_reverse(&self, lat: f64, lon: f64, o: ReverseOptions) -> R<ReverseResult> {
        let mut warnings = W::NONE;
        let status = self.resolve_reverse(lat, lon, o, &mut warnings)?;
        Ok(ReverseResult { status, warnings })
    }
    fn resolve_reverse(
        &self,
        lat: f64,
        lon: f64,
        o: ReverseOptions,
        w: &mut W,
    ) -> R<ReverseStatus> {
        if self.header.profile_flags & 4 == 0 {
            return Ok(ReverseStatus::Unsupported);
        }
        let v = self.view()?;
        let Some(s) = &v.spatial else {
            return Ok(ReverseStatus::Unsupported);
        };
        if !lat.is_finite()
            || !lon.is_finite()
            || o.max_distance_m.is_nan()
            || o.max_distance_m < 0.
        {
            return Ok(InvalidInput);
        }
        if !(20.0..46.).contains(&lat) || !(122.0..154.).contains(&lon) {
            return Ok(SeaOrOutside);
        }
        let mut q = Search::new(lat, lon, o.max_distance_m);
        if q.y >= LAT_MAX_E7 || q.x >= LON_MAX_E7 {
            return Ok(SeaOrOutside);
        }
        let Some(muni_idx) = q.locate(s, o.allow_coastal_margin, w)? else {
            return Ok(SeaOrOutside);
        };
        if muni_idx == u16::MAX {
            return Ok(UndeterminedArea);
        }
        let m = muni_idx as usize;
        let pref_code = *at(v.pref, m)?;
        let lg_code = *at(v.lg, m)?;
        let towns = range(v.towns, m).ok_or(Bounds)?;
        if let Some(index) = s.index {
            q.tree(s, at(index, m)?)?
        } else {
            *w |= W::LITE_PROFILE_TOWN_ONLY;
            let mut coincident = false;
            if let Some(idx) = &s.latitude {
                let band = range(idx.offsets, m).ok_or(Bounds)?;
                let row = |i| idx.town(towns.start, i);
                let mut left = band.start;
                let mut right = band.end;
                while left < right {
                    let mid = left + (right - left) / 2;
                    if v.coord(row(mid)?).ok_or(Bounds)?.lat_e7 < q.y {
                        left = mid + 1
                    } else {
                        right = mid
                    }
                }
                // Each half is ordered by absolute latitude difference. Use
                // the exact squared term from distance(), including ties.
                for mut side in [band.start..left, left..band.end] {
                    let descending = side.end == left;
                    while let Some(i) = if descending {
                        side.next_back()
                    } else {
                        side.next()
                    } {
                        let t = row(i)?;
                        let dy = (v.coord(t).ok_or(Bounds)?.lat_e7 as f64 - q.y as f64) * q.ky;
                        if dy * dy > q.limit {
                            break;
                        }
                        q.town(v, t, &mut coincident)?;
                    }
                }
            } else {
                for t in towns.clone() {
                    q.town(v, t, &mut coincident)?;
                }
            }
            if coincident {
                *w |= W::COINCIDENT_POINTS_EXIST
            }
        }
        let mut a = ReverseMatch {
            match_level: MatchLevel::Municipality,
            pref_code,
            lg_code,
            muni_idx,
            town_idx: None,
            machiaza_id: None,
            block_num: None,
            block_sub: None,
            rsdt_num: None,
            rsdt_sub: None,
            matched_coord: None,
            coord_source: CoordSource::None,
            distance_m: None,
        };
        let Some(p) = q.best else {
            *w |= W::NO_POINT_WITHIN_RADIUS;
            return Ok(if o.allow_municipality_only {
                Resolved(a)
            } else {
                OutOfRadius {
                    pref_code,
                    lg_code,
                    muni_idx,
                }
            });
        };
        let f = p.level_and_flags;
        if f & 64 != 0 {
            *w |= W::COINCIDENT_POINTS_EXIST
        }
        a.coord_source = forward::source((f >> 2) & 14);
        if a.coord_source == CoordSource::IsjSupplement {
            *w |= W::COORD_SUPPLEMENTED
        }
        a.matched_coord = Some(CoordE7 {
            lat_e7: p.lat_e7,
            lon_e7: p.lon_e7,
        });
        a.distance_m = Some(q.limit.sqrt() as f32);
        let mut id = p.ref_id;
        a.match_level = match f & 7 {
            3 => MatchLevel::Town,
            4 => MatchLevel::Block,
            5 => {
                let k = *at(v.rk, id as usize)?;
                a.rsdt_num = Some(k >> 12);
                a.rsdt_sub = Some((k & 4095) as u16).filter(|&x| x != 0);
                id = owner_in(
                    v.addresses,
                    id,
                    *at(v.blocks, towns.start)? as usize..*at(v.blocks, towns.end)? as usize,
                )? as u32;
                MatchLevel::Rsdt
            }
            _ => return Err(InvalidIndex),
        };
        if f & 7 >= 4 {
            let k = *at(v.bk, id as usize)?;
            a.block_num = Some((k >> 16) as u32);
            a.block_sub = Some(k as u16).filter(|&x| x != 0);
            id = owner_in(v.blocks, id, towns.clone())? as u32
        }
        if !towns.contains(&(id as usize)) {
            return Err(InvalidIndex);
        }
        a.town_idx = Some(id);
        a.machiaza_id = Some(MachiazaId(*at(v.ids, id as usize)?));
        Ok(Resolved(a))
    }
}
