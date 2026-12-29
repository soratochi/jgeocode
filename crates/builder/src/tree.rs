use super::*;
use stream::{Column, Section};
pub struct Tree {
    pub offsets: Vec<u32>,
    pub duplicates: usize,
    index: Vec<RevMuniIndex>,
    nodes: Vec<FlatRTreeNode>,
    points: Column,
    packed_nodes: Column,
}
fn hilbert(p: &RevPoint) -> u64 {
    let (mut x, mut y) = (p.lon_e7 as u64, p.lat_e7 as u64);
    let mut h = 0;
    for i in (0..31).rev() {
        let (a, b) = ((x >> i) & 1, (y >> i) & 1);
        h = (h << 2) | ((3 * a) ^ b);
        if b == 0 {
            if a == 1 {
                x = !x;
                y = !y
            }
            std::mem::swap(&mut x, &mut y)
        }
    }
    h
}
impl Tree {
    pub fn new(dir: &Path) -> Result<Self> {
        Ok(Self {
            offsets: vec![],
            duplicates: 0,
            index: vec![],
            nodes: vec![],
            points: Column::new(dir, "points")?,
            packed_nodes: Column::new(dir, "nodes")?,
        })
    }
    pub fn section(self, dir: &Path) -> Result<Section> {
        let mut index = Column::new(dir, "index")?;
        index.append(&self.index)?;
        Section::grouped(
            SectionKind::RevPoints,
            vec![index, self.packed_nodes, self.points],
        )
    }
    pub fn pack(&mut self, mut points: Vec<RevPoint>) -> Result<()> {
        if self.offsets.is_empty() {
            self.offsets.push(0)
        }
        points.sort_by_cached_key(|p| (hilbert(p), priority(p)));
        points.dedup_by(|b, a| {
            if (a.lat_e7, a.lon_e7) == (b.lat_e7, b.lon_e7) {
                a.level_and_flags |= HAS_COINCIDENT_POINTS;
                self.duplicates += 1;
                true
            } else {
                false
            }
        });
        let mut idx = RevMuniIndex {
            root_node: u32::MAX,
            point_offset: self.points.count.try_into()?,
            point_count: points.len().try_into()?,
            ..Default::default()
        };
        let mut start = self.points.count;
        let mut level: Vec<_> = points
            .iter()
            .map(|p| (p.lat_e7, p.lon_e7, p.lat_e7, p.lon_e7))
            .collect();
        while !level.is_empty() {
            idx.tree_height += 1;
            if idx.tree_height as usize > MAX_RTREE_HEIGHT {
                return Err("tree too tall".into());
            }
            let base = self.packed_nodes.count + self.nodes.len();
            let mut next = vec![];
            for chunk in level.chunks(16) {
                let (a, b, c, d) = chunk
                    .iter()
                    .copied()
                    .reduce(|(a, b, c, d), (e, f, g, h)| (a.min(e), b.min(f), c.max(g), d.max(h)))
                    .unwrap();
                self.nodes.push(FlatRTreeNode {
                    min_lat_e7: a,
                    min_lon_e7: b,
                    max_lat_e7: c,
                    max_lon_e7: d,
                    child_start: start.try_into()?,
                    child_count: chunk.len() as u16,
                    is_leaf: u8::from(idx.tree_height == 1),
                    reserved: 0,
                });
                next.push((a, b, c, d));
                start += chunk.len()
            }
            if next.len() == 1 {
                idx.root_node = base.try_into()?;
                break;
            }
            start = base;
            level = next
        }
        self.points.append(&points)?;
        self.packed_nodes.append(&std::mem::take(&mut self.nodes))?;
        self.offsets.push(self.points.count.try_into()?);
        self.index.push(idx);
        Ok(())
    }
}
