use super::*;
use geo::{
    BooleanOps, BoundingRect, Buffer, Coord, Distance, Euclidean, LineString, MapCoords,
    MultiPolygon, Orient, Point, Polygon, orient::Direction,
};
use geo::{Intersects, Simplify};
type Shape = MultiPolygon<f64>;

// Thousands of islands may share one code. Avoid overlaying an ever-growing
// coastline for each island. Keep the reduction order deterministic.
fn dissolve(mut parts: Vec<Shape>) -> Shape {
    while parts.len() > 1 {
        let mut iter = parts.into_iter();
        parts = Vec::with_capacity(iter.len().div_ceil(2));
        while let Some(a) = iter.next() {
            parts.push(match iter.next() {
                Some(b) => a.union(&b),
                None => a,
            });
        }
    }
    parts.pop().unwrap_or_else(|| MultiPolygon(vec![]))
}

#[test]
fn opposite_clips_share_endpoints() {
    let a = vec![(-900, -30), (42123, 11232), (13043, 35512)];
    let b = a.iter().rev().copied().collect();
    let mut left = clip(a, 0, 0, 31250);
    let mut right = clip(b, 0, 0, 31250);
    left.sort_unstable();
    right.sort_unstable();
    assert_eq!(left, right);
}
#[test]
fn crossed_ring_is_noded() {
    use geo::Contains;
    let p = polygon(&json!([[
        [139., 35.],
        [139.01, 35.01],
        [139., 35.01],
        [139.01, 35.],
        [139., 35.]
    ]]))
    .unwrap();
    let land = MultiPolygon(vec![p]).union(&MultiPolygon(vec![]));
    assert!(land.contains(&Point::new(139.005, 35.001)));
    assert!(land.contains(&Point::new(139.005, 35.009)));
    assert!(!land.contains(&Point::new(139.001, 35.005)));
}
pub struct Land {
    areas: BTreeMap<u32, Shape>,
    radius: f64,
    margins: BTreeMap<u32, Shape>,
    cuts: usize,
    overlaps: usize,
}
impl SpatialValidator for Land {
    fn contains(&self, lg: u32, lat: f64, lon: f64) -> bool {
        let p = Point::new((lon * 1e7).round() / 1e7, (lat * 1e7).round() / 1e7);
        [self.areas.get(&lg), self.margins.get(&lg)]
            .into_iter()
            .flatten()
            .any(|g| g.intersects(&p))
    }
}
fn polygon(v: &Value) -> Result<Polygon> {
    let mut lines = vec![];
    for ring in v.as_array().ok_or("rings")? {
        let mut pts = vec![];
        for p in ring.as_array().ok_or("ring")? {
            let x = p.get(0).and_then(Value::as_f64).ok_or("longitude")?;
            let y = p.get(1).and_then(Value::as_f64).ok_or("latitude")?;
            if !(122.0..=154.).contains(&x) || !(20.0..=46.).contains(&y) {
                return Err("polygon outside Japan grid".into());
            }
            pts.push(Coord {
                x: (x * 1e7).round() / 1e7,
                y: (y * 1e7).round() / 1e7,
            });
        }
        pts.dedup();
        if pts.len() < 3 {
            return Err("short ring".into());
        }
        lines.push(LineString::new(pts))
    }
    let mut lines = lines.into_iter();
    Ok(
        Polygon::new(lines.next().ok_or("empty polygon")?, lines.collect())
            .orient(Direction::Default),
    )
}
fn project(p: &Shape, k: f64) -> Shape {
    p.map_coords(|c| Coord {
        x: c.x * k,
        y: c.y * 110950.,
    })
}
fn inverse(p: &Shape, k: f64) -> Shape {
    p.map_coords(|c| Coord {
        x: c.x / k,
        y: c.y / 110950.,
    })
}
// Approximate the zero contour of the signed distance difference over each
// overlap. Subdivide ambiguous triangles; use complementary differences so
// that a pair shares exactly one cut even near curved shores.
fn partition(overlap: &Shape, a: &Shape, b: &Shape, radius: f64) -> Shape {
    fn visit(t: [Coord; 3], f: &impl Fn(Coord) -> f64, depth: u8, out: &mut Vec<Polygon>) {
        let [p, q, r] = t;
        let ds = t.map(f);
        let len = |a: Coord, b: Coord| (a.x - b.x).hypot(a.y - b.y);
        let size = len(p, q).max(len(q, r)).max(len(r, p));
        let middle = |a: Coord, b: Coord| (a + b) / 2.;
        let (u, v, w) = (middle(p, q), middle(q, r), middle(r, p));
        let [x, y, z] = ds;
        let err = [
            f(u) - (x + y) / 2.,
            f(v) - (y + z) / 2.,
            f(w) - (z + x) / 2.,
            f((p + q + r) / 3.) - (x + y + z) / 3.,
        ]
        .into_iter()
        .map(f64::abs)
        .fold(0., f64::max);
        if depth < 18 && size > 0.20 && ds.iter().all(|d| d.abs() <= 2. * size) && err > 0.15 {
            for sub in [[p, u, w], [u, q, v], [w, v, r], [u, v, w]] {
                visit(sub, f, depth + 1, out)
            }
            return;
        }
        let mut pts = vec![];
        for ((a, x), (b, y)) in t
            .into_iter()
            .zip(ds)
            .zip(t.into_iter().zip(ds).cycle().skip(1))
        {
            if x <= 0. {
                pts.push(a)
            }
            if (x <= 0.) != (y <= 0.) {
                pts.push(a + (b - a) * (x / (x - y)))
            }
        }
        if pts.len() >= 3 {
            out.push(Polygon::new(LineString::new(pts), vec![]))
        }
    }
    let mut keep = vec![];
    for p in overlap {
        let Some(rect) = p.bounding_rect() else {
            continue;
        };
        let k = 111320. * rect.center().y.to_radians().cos();
        // Artificial clip edges lie outside the r-neighbourhood of the overlap.
        let pad = Coord {
            x: 2. * radius / k,
            y: 2. * radius / 110950.,
        };
        let window = geo::Rect::new(rect.min() - pad, rect.max() + pad).to_polygon();
        let a = project(&a.intersection(&window), k);
        let b = project(&b.intersection(&window), k);
        let f = |c| Euclidean.distance(&Point(c), &a) - Euclidean.distance(&Point(c), &b);
        let shape = project(&MultiPolygon(vec![p.clone()]), k);
        let Some(rect) = shape.bounding_rect() else {
            continue;
        };
        let l = rect.min();
        let h = rect.max();
        let mut tris = vec![];
        visit([l, Coord { x: h.x, y: l.y }, h], &f, 0, &mut tris);
        visit([l, h, Coord { x: l.x, y: h.y }], &f, 0, &mut tris);
        keep.extend(inverse(&shape.intersection(&MultiPolygon(tris)), k))
    }
    MultiPolygon(keep)
}
impl Land {
    pub fn load(dir: &Path, source: &Value) -> Result<Option<Self>> {
        let path = dir.join("boundary.geojson");
        if !path.try_exists()? {
            return Ok(None);
        }
        let data: Value = serde_json::from_slice(&fs::read(path)?)?;
        let mut parts = BTreeMap::<u32, Vec<Shape>>::new();
        for feature in data["features"]
            .as_array()
            .ok_or("GeoJSON FeatureCollection")?
        {
            let pr = &feature["properties"];
            let code = pr
                .get("lg_code")
                .or_else(|| pr.get("N03_007"))
                .ok_or("missing lg_code")?;
            let code = if code.is_null() || code == "" || code == "undetermined" {
                0
            } else {
                let raw = code
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| code.to_string());
                let n = raw.parse::<u32>()?;
                if raw.len() == 5 && raw.ends_with("000") {
                    0
                } else if raw.len() == 5 {
                    (0..10)
                        .map(|d| n * 10 + d)
                        .find(|&n| validate_lg_code(n))
                        .ok_or("N03 code")?
                } else if validate_lg_code(n) {
                    n
                } else {
                    return Err("lg_code".into());
                }
            };
            let g = &feature["geometry"];
            let v = &g["coordinates"];
            let polys = match g["type"].as_str() {
                Some("Polygon") => std::slice::from_ref(v),
                Some("MultiPolygon") => v.as_array().ok_or("polygons")?.as_slice(),
                _ => return Err("unsupported geometry".into()),
            };
            for p in polys {
                // Even-odd overlay nodes self-intersections before dissolving features.
                let shape = MultiPolygon(vec![polygon(p)?]).union(&MultiPolygon(vec![]));
                parts.entry(code).or_default().push(shape);
            }
        }
        drop(data);
        let areas = parts
            .into_iter()
            .map(|(code, group)| (code, dissolve(group)))
            .collect();
        let radius = match source.get("coastal_margin_m") {
            Some(r) => r
                .as_f64()
                .filter(|r| *r >= 0.)
                .ok_or("invalid coastal margin")?,
            None => 25.,
        };
        let mut land = Self {
            areas,
            radius,
            margins: BTreeMap::new(),
            cuts: 0,
            overlaps: 0,
        };
        land.prepare();
        Ok(Some(land))
    }
    fn prepare(&mut self) {
        let mut layers = vec![];
        // U is the union of the original land shapes. Restrict each difference
        // to members whose bounds touch the expanded component.
        let mask: Vec<_> = self
            .areas
            .values()
            .flat_map(|g| g.iter())
            .filter_map(|p| Some((p.bounding_rect()?, p)))
            .collect();
        let mut boxes = Vec::new();
        for (&code, land) in &self.areas {
            let bounds = land.bounding_rect();
            // BTreeMap order fixes the first matching land owner independently of input order.
            for ((_, other, _), prev) in layers.iter().zip(&boxes) {
                if bounds.zip(*prev).is_some_and(|(a, b)| a.intersects(&b))
                    && !land.intersection(*other).0.is_empty()
                {
                    self.overlaps += 1
                }
            }
            boxes.push(bounds);
            layers.push((code, land, MultiPolygon(vec![])));
        }
        for (m, p, margin) in &mut layers {
            if self.radius > 0. && *m != 0 {
                let mut parts = Vec::new();
                for poly in p.into_iter() {
                    let Some(b) = poly.bounding_rect() else {
                        continue;
                    };
                    let k = 111320. * b.center().y.to_radians().cos();
                    let projected = project(&MultiPolygon(vec![poly.clone()]), k);
                    // Split the disk dilation for dense coasts. The short first pass closes
                    // sub-metre notches before a large round join is generated at every vertex.
                    // Simplification is confined to the buffered copy, never the land mask.
                    let expanded = if poly.exterior().0.len() > 256 && self.radius > 1. {
                        let grown = projected.buffer(0.5);
                        let mut result = MultiPolygon(vec![]);
                        for component in &grown {
                            let simple = component.simplify(0.04);
                            let seed = if simple.exterior().0.len() >= 4 {
                                &simple
                            } else {
                                component
                            };
                            result = result.union(&seed.buffer(self.radius - 0.5));
                        }
                        result
                    } else {
                        projected.buffer(self.radius)
                    };
                    let mut sea = inverse(&expanded, k);
                    if let Some(bounds) = sea.bounding_rect() {
                        for (_, land) in mask.iter().filter(|(r, _)| r.intersects(&bounds)) {
                            sea = sea.difference(*land)
                        }
                    }
                    if !sea.0.is_empty() {
                        parts.push(sea);
                    }
                }
                *margin = dissolve(parts);
            }
        }
        let bounds: Vec<_> = layers.iter().map(|(_, _, g)| g.bounding_rect()).collect();
        for i in 0..layers.len() {
            let (left, right) = layers.split_at_mut(i);
            let Some((_, a, ma)) = right.first_mut() else {
                continue;
            };
            let Some(Some(rect)) = bounds.get(i) else {
                continue;
            };
            for ((_, b, mb), other) in left.iter_mut().zip(&bounds) {
                if !other.is_some_and(|r| r.intersects(rect)) {
                    continue;
                }
                let both = ma.intersection(mb);
                if both.0.is_empty() {
                    continue;
                }
                self.cuts += 1;
                // Snap once and subtract the resulting shared edge from the other shore.
                let snap = |g: Shape| {
                    g.map_coords(|c| Coord {
                        x: (c.x * 1e7).round() / 1e7,
                        y: (c.y * 1e7).round() / 1e7,
                    })
                };
                let ours = snap(partition(&both, a, b, self.radius));
                *ma = snap(ma.difference(&both).union(&ours));
                *mb = snap(mb.difference(ma));
            }
        }
        for (code, _, margin) in layers {
            self.margins.insert(code, margin);
        }
    }
    pub fn grid(&self, lg: &[u32]) -> Result<Grid> {
        let mut grid = Grid {
            cuts: self.cuts,
            overlaps: self.overlaps,
            ..Grid::default()
        };
        for (&code, land) in &self.areas {
            let m = if code == 0 {
                u16::MAX
            } else if let Ok(i) = lg.binary_search(&code) {
                i.try_into()?
            } else {
                grid.unknown.push(format!("{code:06}"));
                u16::MAX
            };
            grid.add(m, false, land)?;
        }
        for (&code, margin) in &self.margins {
            if let Ok(i) = lg.binary_search(&code) {
                grid.add(i.try_into()?, true, margin)?
            }
        }
        grid.finish()?;
        Ok(grid)
    }
}
type XY = (i64, i64);
type Rings = Vec<Vec<XY>>;
fn area(v: &[XY]) -> i64 {
    v.iter()
        .zip(v.iter().cycle().skip(1))
        .map(|(&(x, y), &(a, b))| x * b - y * a)
        .sum()
}
fn clip(mut v: Vec<XY>, x: i64, y: i64, step: i64) -> Vec<XY> {
    for (swap, bound, lower) in [
        (false, x, true),
        (false, x + step, false),
        (true, y, true),
        (true, y + step, false),
    ] {
        let flip = |(a, b)| if swap { (b, a) } else { (a, b) };
        let mut out = vec![];
        for (&p, &q) in v.iter().zip(v.iter().cycle().skip(1)) {
            let ((a, b), (c, d)) = (flip(p), flip(q));
            let inside = |n| if lower { n >= bound } else { n <= bound };
            if inside(a) {
                out.push(p)
            }
            if inside(a) != inside(c) {
                // Round the absolute intersection, independent of edge direction.
                let den = (c - a).abs();
                let num = b * den + (d - b) * (bound - a).abs();
                out.push(flip((bound, (num + den / 2) / den)))
            }
        }
        out.dedup();
        if out.first() == out.last() {
            out.pop();
        }
        v = out;
        if v.len() < 3 {
            return vec![];
        }
    }
    v
}
fn slice(rings: &Rings, x: i64, y: i64, step: i64) -> (Rings, i64) {
    let mut parts = vec![];
    let mut sum = 0;
    for (i, r) in rings.iter().enumerate() {
        let mut v = clip(r.clone(), x, y, step);
        for p in &mut v {
            p.0 -= x;
            p.1 -= y
        }
        let a = area(&v).abs();
        if a == 0 {
            if i == 0 {
                break;
            }
            continue;
        }
        sum += if i == 0 { a } else { -a };
        parts.push(v);
    }
    (parts, sum)
}
#[derive(Default)]
pub struct Grid {
    l1: Vec<u32>,
    l2: Vec<u32>,
    cells: Vec<BoundaryCellHeader>,
    polys: Vec<BoundaryPolyHeader>,
    rings: Vec<BoundaryRing>,
    verts: Vec<VertexI16>,
    cuts: usize,
    unknown: Vec<String>,
    overlaps: usize,
    max: usize,
    pieces: BTreeMap<usize, Vec<(u16, bool, Rings)>>,
}
impl Grid {
    fn add(&mut self, m: u16, margin: bool, shape: &Shape) -> Result<()> {
        for p in shape.orient(Direction::Default) {
            let snap = |c: &Coord| {
                (
                    ((c.x * 1e7).round() as i64 - LON_MIN_E7 as i64),
                    ((c.y * 1e7).round() as i64 - LAT_MIN_E7 as i64),
                )
            };
            let rings: Rings = std::iter::once(p.exterior())
                .chain(p.interiors())
                .map(|r| r.0.iter().map(snap).collect())
                .collect();
            let Some(b) = p.bounding_rect() else { continue };
            let (x0, y0) = snap(&b.min());
            let (x1, y1) = snap(&b.max());
            let step = i64::from(L1_STEP_E7);
            self.l1.resize(L1_ROWS * L1_COLS, 0);
            for row in y0.max(0) / step..=(y1 - 1).min(L1_ROWS as i64 * step - 1) / step {
                for col in x0.max(0) / step..=(x1 - 1).min(L1_COLS as i64 * step - 1) / step {
                    let block = row as usize * L1_COLS + col as usize;
                    let (local, sum) = slice(&rings, col * step, row * step, step);
                    if sum <= 0 {
                        continue;
                    }
                    let small = i64::from(L2_STEP_E7);
                    for sub in 0..256 {
                        let (parts, area) =
                            slice(&local, (sub % 16) * small, (sub / 16) * small, small);
                        if area > 0 {
                            self.pieces
                                .entry(block * 256 + sub as usize)
                                .or_default()
                                .push((m, margin, parts))
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn cell(&mut self, key: usize) -> Result<u32> {
        let Some(parts) = self.pieces.remove(&key) else {
            return Ok(0);
        };
        let mut c = BoundaryCellHeader {
            poly_offset: self.polys.len().try_into()?,
            poly_count: parts.len().try_into()?,
            flags: 0,
        };
        let before = self.verts.len();
        for (m, margin, rings) in parts {
            if c.poly_count == 1
                && rings.len() == 1
                && rings
                    .first()
                    .is_some_and(|v| area(v).abs() == 2 * 31250 * 31250)
            {
                return Ok(TAG_INLAND | u32::from(m) | if margin { CELL_FLAG_MARGIN } else { 0 });
            }
            c.flags |= u16::from(margin) | if m == u16::MAX { 2 } else { 0 };
            self.polys.push(BoundaryPolyHeader {
                muni_idx: m,
                flags: u16::from(margin),
                ring_offset: self.rings.len().try_into()?,
                ring_count: rings.len().try_into()?,
                reserved: 0,
            });
            for (i, v) in rings.into_iter().enumerate() {
                self.rings.push(BoundaryRing {
                    vertex_offset: self.verts.len().try_into()?,
                    vertex_count: v.len().try_into()?,
                    is_hole: u8::from(i != 0),
                    reserved: 0,
                });
                for (x, y) in v {
                    self.verts.push(VertexI16 {
                        dx_e7: x.try_into()?,
                        dy_e7: y.try_into()?,
                    })
                }
            }
        }
        self.max = self.max.max(self.verts.len() - before);
        let id = u32::try_from(self.cells.len())?;
        self.cells.push(c);
        Ok(TAG_MIXED | id)
    }
    fn finish(&mut self) -> Result<()> {
        self.l1.resize(L1_ROWS * L1_COLS, 0);
        while let Some((&key, _)) = self.pieces.first_key_value() {
            let i = key / 256;
            let mut sub = vec![];
            for j in 0..256 {
                sub.push(self.cell(i * 256 + j)?)
            }
            let first = *sub.first().ok_or("empty grid")?;
            let tag = if first & TAG_MASK != TAG_MIXED && sub.iter().all(|&x| x == first) {
                first
            } else {
                let n = u32::try_from(self.l2.len() / 256)?;
                self.l2.extend(sub);
                TAG_MIXED | n
            };
            *self.l1.get_mut(i).ok_or("grid bounds")? = tag
        }
        Ok(())
    }
    pub fn sections(&self) -> Result<Vec<(SectionKind, Vec<u8>)>> {
        Ok(vec![
            (SectionKind::GridL1, compound(&[col(&self.l1)])?),
            (SectionKind::GridL2, compound(&[col(&self.l2)])?),
            (
                SectionKind::BoundaryGeom,
                compound(&[
                    col(&self.cells),
                    col(&self.polys),
                    col(&self.rings),
                    col(&self.verts),
                ])?,
            ),
        ])
    }
    pub fn stats(&self) -> Value {
        let ratios = |cells: &[u32]| {
            let rate = |tag| {
                cells.iter().filter(|&&c| c & TAG_MASK == tag).count() as f64
                    / cells.len().max(1) as f64
            };
            json!({"sea":rate(TAG_SEA),"inland":rate(TAG_INLAND),"boundary":rate(TAG_MIXED)})
        };
        json!({"grid_l1":ratios(&self.l1),"grid_l2":ratios(&self.l2),"max_cell_vertices":self.max,"strait_splits":self.cuts,"overlapping_municipality_pairs":self.overlaps,"unknown_lg_codes":self.unknown,"unknown_count":self.unknown.len()})
    }
}
