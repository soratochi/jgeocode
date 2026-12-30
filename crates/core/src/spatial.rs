use super::*;
pub(super) struct Spatial<'a> {
    pub l1: &'a [u32],
    pub l2: &'a [u32],
    pub cells: &'a [BoundaryCellHeader],
    pub polys: &'a [BoundaryPolyHeader],
    pub rings: &'a [BoundaryRing],
    pub vertices: &'a [VertexI16],
    pub latitude: Option<Latitude<'a>>,
    pub index: Option<&'a [RevMuniIndex]>,
    pub nodes: &'a [FlatRTreeNode],
    pub points: &'a [RevPoint],
}
pub(super) fn at<T>(s: &[T], i: usize) -> Result<&T, HeaderError> {
    s.get(i).ok_or(Bounds)
}
pub(super) fn owner(offsets: &[u32], id: u32) -> Result<usize, HeaderError> {
    let i = offsets
        .partition_point(|&x| x <= id)
        .checked_sub(1)
        .ok_or(Bounds)?;
    if i + 1 >= offsets.len() {
        return Err(Bounds);
    }
    Ok(i)
}
pub(super) struct Latitude<'a> {
    pub offsets: &'a [u32],
    ids: LocalIds<'a>,
}
enum LocalIds<'a> {
    Small(&'a [u16]),
    Wide(&'a [u32]),
}
impl<'a> Latitude<'a> {
    fn read(section: &'a [u8], towns: &[u32]) -> Result<Self, HeaderError> {
        let offsets = column::<u32>(section, 0)?;
        let header: &SubHeader =
            bytemuck::try_from_bytes(section.get(..64).ok_or(Bounds)?).map_err(|_| Alignment)?;
        if header.offsets[0] != 64
            || (header.offsets[1] as usize) < 64 + std::mem::size_of_val(offsets)
        {
            return Err(Bounds);
        }
        let wide = towns.windows(2).any(|w| w[1].saturating_sub(w[0]) > 65536);
        let ids = if wide {
            LocalIds::Wide(column(section, 1)?)
        } else {
            LocalIds::Small(column(section, 1)?)
        };
        Ok(Self { offsets, ids })
    }
    pub fn town(&self, base: usize, i: usize) -> Result<usize, HeaderError> {
        let id = match self.ids {
            LocalIds::Small(ids) => *at(ids, i)? as usize,
            LocalIds::Wide(ids) => *at(ids, i)? as usize,
        };
        base.checked_add(id).ok_or(Bounds)
    }
}
impl<'a> Spatial<'a> {
    pub fn check_latitude(&self, v: &View<'_>) -> Result<(), HeaderError> {
        let index = self.latitude.as_ref().ok_or(Bounds)?;
        let len = match index.ids {
            LocalIds::Small(s) => s.len(),
            LocalIds::Wide(s) => s.len(),
        };
        if v.towns.len() != v.lg.len() + 1
            || v.towns.first() != Some(&0)
            || v.towns.last().copied().map(|x| x as usize) != Some(v.flags.len())
            || index.offsets.len() != v.towns.len()
            || index.offsets.first() != Some(&0)
            || index.offsets.last().copied().map(|x| x as usize) != Some(len)
        {
            return Err(InvalidCsr);
        }
        for m in 0..v.lg.len() {
            let towns = range(v.towns, m).ok_or(Bounds)?;
            let ids = range(index.offsets, m).ok_or(Bounds)?;
            if ids.start > ids.end
                || ids.end > len
                || v.flags
                    .get(towns.clone())
                    .ok_or(Bounds)?
                    .iter()
                    .filter(|&&f| f & 14 != 0)
                    .count()
                    != ids.len()
            {
                return Err(InvalidCsr);
            }
            let mut prev = None;
            for i in ids {
                let t = index.town(towns.start, i)?;
                let key = (*at(v.lat, t)?, *at(v.lon, t)?, t);
                if !towns.contains(&t)
                    || *at(v.parents, t)? as usize != m
                    || *at(v.flags, t)? & 14 == 0
                    || prev.is_some_and(|p| p >= key)
                {
                    return Err(InvalidIndex);
                }
                prev = Some(key);
            }
        }
        Ok(())
    }

    pub fn read(d: &'a Indexed<'_>) -> Result<Option<Self>, HeaderError> {
        let present = |k: SectionKind| d.sections.get(k as usize).is_some_and(Option::is_some);
        if ![GridL1, GridL2, BoundaryGeom].into_iter().all(present) {
            return Ok(None);
        }
        let g = d.section(BoundaryGeom)?;
        let mut s = Self {
            l1: column(d.section(GridL1)?, 0)?,
            l2: column(d.section(GridL2)?, 0)?,
            cells: column(g, 0)?,
            polys: column(g, 1)?,
            rings: column(g, 2)?,
            vertices: column(g, 3)?,
            index: None,
            latitude: if present(TownLatIndex) {
                let section = d.section(TownLatIndex)?;
                let towns = column::<u32>(d.section(MuniTable)?, 5)?;
                Some(Latitude::read(section, towns)?)
            } else {
                None
            },
            nodes: &[],
            points: &[],
        };
        if present(RevPoints) {
            let p = d.section(RevPoints)?;
            s.index = Some(column(p, 0)?);
            s.nodes = column(p, 1)?;
            s.points = column(p, 2)?
        }
        Ok(Some(s))
    }
    pub fn verify(&self, v: &View<'_>) -> Result<(), HeaderError> {
        let check = |ok| if ok { Ok(()) } else { Err(InvalidIndex) };
        let valid = |m: u16| m == u16::MAX || (m as usize) < v.lg.len();
        check(self.l1.len() == L1_ROWS * L1_COLS && self.l2.len() % 256 == 0)?;
        for (grid, count) in [(self.l1, self.l2.len() / 256), (self.l2, self.cells.len())] {
            for &c in grid {
                check(match c & TAG_MASK {
                    TAG_SEA => c == 0,
                    TAG_INLAND => {
                        valid(c as u16)
                            && c & 0x1fff0000 == 0
                            && (c as u16 != MUNI_IDX_UNDETERMINED || c & CELL_FLAG_MARGIN == 0)
                    }
                    TAG_MIXED => ((c & !TAG_MASK) as usize) < count,
                    _ => false,
                })?
            }
        }
        for c in self.cells {
            let ps = span(self.polys, c.poly_offset, c.poly_count).ok_or(Bounds)?;
            check(!ps.is_empty() && ps.is_sorted_by_key(|p| p.flags) && c.flags & !3 == 0)?;
        }
        for p in self.polys {
            check(
                valid(p.muni_idx)
                    && (p.muni_idx != MUNI_IDX_UNDETERMINED || p.flags == 0)
                    && p.flags <= 1
                    && p.reserved == 0
                    && p.ring_count > 0,
            )?;
            for (i, r) in span(self.rings, p.ring_offset, p.ring_count)
                .ok_or(Bounds)?
                .iter()
                .enumerate()
            {
                check(r.is_hole == u8::from(i != 0))?
            }
        }
        for r in self.rings {
            check(
                r.reserved == 0
                    && r.vertex_count >= 3
                    && span(self.vertices, r.vertex_offset, r.vertex_count).is_some(),
            )?
        }
        for p in self.vertices {
            check((-250..=31500).contains(&p.dx_e7) && (-250..=31500).contains(&p.dy_e7))?
        }
        let Some(index) = self.index else {
            return check(v.rev.iter().all(|&x| x == 0));
        };
        check(index.len() == v.lg.len())?;
        let mut next = 0;
        let mut offset = 0usize;
        for (m, idx) in index.iter().enumerate() {
            let end = offset.checked_add(idx.point_count as usize).ok_or(Bounds)?;
            check(
                idx.reserved == 0
                    && idx.point_offset as usize == offset
                    && range(v.rev, m) == Some(offset..end),
            )?;
            for p in self.points.get(offset..end).ok_or(Bounds)? {
                let t = match p.level_and_flags & 7 {
                    3 => p.ref_id as usize,
                    4 => owner(v.blocks, p.ref_id)?,
                    5 => owner(v.blocks, owner(v.addresses, p.ref_id)? as u32)?,
                    _ => return Err(InvalidIndex),
                };
                check(
                    *at(v.parents, t)? as usize == m
                        && p.reserved == [0; 3]
                        && (1..=5).contains(&((p.level_and_flags >> 3) & 7))
                        && p.level_and_flags < 128,
                )?;
                checked_point(CoordE7 {
                    lat_e7: p.lat_e7,
                    lon_e7: p.lon_e7,
                })?;
            }
            // Reconstruct each packed level. Children can only reference the preceding level.
            let mut start = offset;
            let mut count = end - offset;
            offset = end;
            if count == 0 {
                check(idx.root_node == u32::MAX && idx.tree_height == 0)?;
                continue;
            }
            for h in 1..=MAX_RTREE_HEIGHT {
                let level = next;
                for i in (0..count).step_by(16) {
                    let n = at(self.nodes, next)?;
                    next += 1;
                    let len = (count - i).min(16);
                    check(
                        n.child_start as usize == start + i
                            && n.child_count as usize == len
                            && n.is_leaf == u8::from(h == 1)
                            && n.reserved == 0,
                    )?;
                    let mut bounds = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                    for j in start + i..start + i + len {
                        let (a, b, c, d) = if h == 1 {
                            let p = at(self.points, j)?;
                            (p.lat_e7, p.lon_e7, p.lat_e7, p.lon_e7)
                        } else {
                            let child = at(self.nodes, j)?;
                            (
                                child.min_lat_e7,
                                child.min_lon_e7,
                                child.max_lat_e7,
                                child.max_lon_e7,
                            )
                        };
                        bounds = (
                            bounds.0.min(a),
                            bounds.1.min(b),
                            bounds.2.max(c),
                            bounds.3.max(d),
                        );
                    }
                    check(bounds == (n.min_lat_e7, n.min_lon_e7, n.max_lat_e7, n.max_lon_e7))?;
                }
                start = level;
                count = next - level;
                if count == 1 {
                    check(idx.tree_height as usize == h && idx.root_node as usize == level)?;
                    break;
                }
                check(h < MAX_RTREE_HEIGHT)?;
            }
        }
        check(next == self.nodes.len() && offset == self.points.len())
    }
}

#[cfg(feature = "reverse")]
pub(super) fn owner_in(
    offsets: &[u32],
    id: u32,
    parents: std::ops::Range<usize>,
) -> Result<usize, HeaderError> {
    let local = offsets.get(parents.start..=parents.end).ok_or(Bounds)?;
    Ok(parents.start + owner(local, id)?)
}
#[cfg(all(test, feature = "reverse"))]
#[test]
fn empty_parent_ranges() {
    let offsets = [0, 0, 4, 4, 6];
    assert_eq!(owner_in(&offsets, 3, 0..3).unwrap(), 1);
    assert_eq!(owner_in(&offsets, 4, 2..4).unwrap(), 3);
    assert!(owner_in(&offsets, 4, 0..3).is_err());
}
