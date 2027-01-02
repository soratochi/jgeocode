use rayon::prelude::*;
use rstar::{AABB, RTree, primitives::GeomWithData};
fn envelope(b: geo::Rect) -> AABB<[f64; 2]> {
    AABB::from_corners([b.min().x, b.min().y], [b.max().x, b.max().y])
}
#[derive(Deserialize)]
struct Collection<'a> {
    #[serde(borrow)]
    features: Vec<&'a serde_json::value::RawValue>,
}
use super::*;
use geo::{Area, Intersects, Simplify};
use geo::{
    BooleanOps, BoundingRect, Buffer, Coord, Distance, Euclidean, LineString, MapCoords,
    MultiPolygon, Orient, Point, Polygon, orient::Direction,
};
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
    let land = checked_shape(&p).unwrap();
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
        let raw = ring.as_array().ok_or("ring")?;
        if raw.len() < 4 {
            return Err("short ring".into());
        }
        // Compare numeric positions before E7 rounding can hide an open ring.
        let first = raw.first().and_then(Value::as_array).ok_or("longitude")?;
        let last = raw.last().and_then(Value::as_array).ok_or("longitude")?;
        if first
            .iter()
            .map(Value::as_f64)
            .ne(last.iter().map(Value::as_f64))
        {
            return Err("unclosed ring".into());
        }
        let mut pts = vec![];
        for p in raw {
            let x = p.get(0).and_then(Value::as_f64).ok_or("longitude")?;
            let y = p.get(1).and_then(Value::as_f64).ok_or("latitude")?;
            if let Some(extra) = p.as_array().and_then(|position| position.get(2..)) {
                if !extra.iter().all(|v| v.as_f64().is_some_and(f64::is_finite)) {
                    return Err("invalid extra coordinate".into());
                }
            }
            if !(122.0..=154.).contains(&x) || !(20.0..=46.).contains(&y) {
                return Err("polygon outside Japan grid".into());
            }
            pts.push(Coord {
                x: (x * 1e7).round() / 1e7,
                y: (y * 1e7).round() / 1e7,
            });
        }
        pts.dedup();
        // The closing point repeats the first vertex.
        if !matches!(pts.as_slice(), [a, b, rest @ ..] if rest.iter().any(|p| p != a && p != b)) {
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
fn collinear(ring: &LineString) -> bool {
    let mut points = ring
        .coords()
        .map(|p| ((p.x * 1e7).round() as i128, (p.y * 1e7).round() as i128));
    let Some((x, y)) = points.next() else {
        return true;
    };
    let Some((u, v)) = points.find(|&p| p != (x, y)) else {
        return true;
    };
    points.all(|(a, b)| (a - x) * (v - y) == (b - y) * (u - x))
}

fn checked_shape(p: &Polygon) -> Result<Shape> {
    use geo::{Relate, coordinate_position::CoordPos::OnBoundary, dimensions::Dimensions};
    if collinear(p.exterior()) {
        return Err("zero-area exterior ring".into());
    }
    // The signed area of a crossed ring can cancel even when both lobes
    // contain land. Measure after even-odd overlay, excluding holes.
    let empty = MultiPolygon(vec![]);
    let shape = p.union(&empty);
    if p.interiors().is_empty() {
        if shape.unsigned_area() == 0.0 {
            return Err("zero-area exterior ring".into());
        }
        return Ok(shape);
    }
    // Overlay uses a local floating-point grid per ring. Compare the noded
    // faces on the same E7 grid, without changing the output geometry.
    let faces = |ring: &LineString| {
        Polygon::new(ring.clone(), vec![])
            .union(&empty)
            .map_coords(|p| Coord {
                x: (p.x * 1e7).round(),
                y: (p.y * 1e7).round(),
            })
    };
    let outer = faces(p.exterior());
    if outer.unsigned_area() == 0.0 {
        return Err("zero-area exterior ring".into());
    }
    for ring in p.interiors() {
        if collinear(ring) {
            continue;
        }
        let hole = faces(ring);
        if hole.unsigned_area() == 0.0 {
            continue;
        }
        let relation = outer.relate(&hole);
        if !relation.is_covers() {
            return Err("hole outside exterior ring".into());
        }
        if relation.get(OnBoundary, OnBoundary) == Dimensions::OneDimensional {
            return Err("hole shares exterior edge".into());
        }
    }
    if shape.unsigned_area() == 0.0 {
        return Err("empty polygon after holes".into());
    }
    Ok(shape)
}

#[test]
fn hole_contact_and_concave_exterior() {
    let shell = json!([
        [139, 35],
        [142, 35],
        [142, 38],
        [141, 38],
        [141, 36],
        [140, 36],
        [140, 38],
        [139, 38],
        [139, 35]
    ]);
    let check = |hole: Value| checked_shape(&polygon(&json!([shell, hole])).unwrap());
    // All vertices are inside but the top edge crosses the notch.
    assert!(
        check(json!([
            [139.5, 37],
            [141.5, 37],
            [140.5, 35.5],
            [139.5, 37]
        ]))
        .is_err()
    );
    assert!(check(json!([[139, 36], [139.5, 36], [139.5, 37], [139, 36]])).is_ok());
    assert!(check(json!([[139, 36], [139.5, 36], [139, 37], [139, 36]])).is_err());
    assert!(check(shell.clone()).is_err());
}

#[test]
fn small_non_collinear_exterior_survives() {
    let ring = json!([[139, 35], [139.0000001, 35], [139, 35.0000001], [139, 35]]);
    assert!(checked_shape(&polygon(&json!([ring])).unwrap()).is_ok());
}

#[test]
fn extra_coordinates_and_exterior_area() {
    let xy = json!([[139, 35], [140, 35], [139, 36], [139, 35]]);
    let xyz = json!([
        [139, 35, 1, 2],
        [140, 35, -1.5],
        [139, 36],
        [139, 35, 1.0, 2]
    ]);
    assert_eq!(
        polygon(&json!([xy])).unwrap(),
        polygon(&json!([xyz])).unwrap()
    );
    let mut open = xyz.clone();
    open[3][2] = json!(3);
    assert_eq!(
        polygon(&json!([open])).unwrap_err().to_string(),
        "unclosed ring"
    );
    let mut invalid = xyz.clone();
    invalid[1][2] = Value::Null;
    assert!(polygon(&json!([xy, invalid])).is_err());
    let flat = json!([[139, 35], [139.1, 35.00000001], [139.2, 35], [139, 35]]);
    assert!(checked_shape(&polygon(&json!([flat, xy])).unwrap()).is_err());
    assert!(checked_shape(&polygon(&json!([xy, flat])).unwrap()).is_ok());
}

#[test]
fn ring_validation_before_and_after_e7_rounding() {
    let a = json!([139, 35]);
    let b = json!([140, 35]);
    let c = json!([139, 36]);
    let near = json!([139.00000001, 35]);
    for ring in [
        json!([a, b, c]),
        json!([a, b, a]),
        json!([a, b, near, a]),
        json!([a, b, a, b, a]),
    ] {
        assert_eq!(
            polygon(&json!([ring])).unwrap_err().to_string(),
            "short ring"
        );
    }
    assert_eq!(
        polygon(&json!([[a, b, c, near]])).unwrap_err().to_string(),
        "unclosed ring"
    );
    assert!(polygon(&json!([[a, b, c, [139.0, 35.0]]])).is_ok());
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
    let keep: Vec<Vec<_>> = overlap
        .0
        .par_iter()
        .map(|p| {
            let mut keep = Vec::new();
            let Some(rect) = p.bounding_rect() else {
                return keep;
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
                return keep;
            };
            let l = rect.min();
            let h = rect.max();
            let mut tris = vec![];
            visit([l, Coord { x: h.x, y: l.y }, h], &f, 0, &mut tris);
            visit([l, h, Coord { x: l.x, y: h.y }], &f, 0, &mut tris);
            keep.extend(inverse(&shape.intersection(&MultiPolygon(tris)), k));
            keep
        })
        .collect();
    MultiPolygon(keep.into_iter().flatten().collect())
}
impl Land {
    pub fn load(dir: &Path, source: &Value, codes: &[u32]) -> Result<Option<Self>> {
        let path = dir.join("boundary.geojson");
        if !path.try_exists()? {
            return Ok(None);
        }
        let start = std::time::Instant::now();
        let mask_only = source
            .get("mask_outside_municipalities")
            .map(|v| v.as_bool().ok_or("invalid mask option"))
            .transpose()?
            .unwrap_or(false);
        let data = fs::read(path)?;
        let collection: Collection = serde_json::from_slice(&data)?;
        let mut parts = BTreeMap::<u32, Vec<Shape>>::new();
        let mut outside = Vec::new();
        for raw_feature in collection.features {
            let feature: Value = serde_json::from_str(raw_feature.get())?;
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
                let polygon = polygon(p)?;
                let shape = checked_shape(&polygon)?;
                if mask_only && code != 0 && codes.binary_search(&code).is_err() {
                    outside.push(polygon);
                    continue;
                }
                parts.entry(code).or_default().push(shape);
            }
        }
        drop(data);
        let areas = parts
            .into_par_iter()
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
        if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
            eprintln!("N03 input + dissolve {:?}", start.elapsed());
        }
        land.prepare(&outside);
        if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
            eprintln!("N03 total {:?}", start.elapsed());
        }
        Ok(Some(land))
    }
    fn prepare(&mut self, outside: &[Polygon]) {
        let start = std::time::Instant::now();
        let mut layers = vec![];
        // U is the union of the original land shapes. Restrict each difference
        // to members whose bounds touch the expanded component.
        let mask: Vec<_> = self
            .areas
            .values()
            .flat_map(|g| g.iter())
            .chain(outside)
            .filter_map(|p| Some((p.bounding_rect()?, p)))
            .collect();
        let index = RTree::bulk_load(
            mask.iter()
                .enumerate()
                .map(|(i, (r, _))| {
                    GeomWithData::new(rstar::primitives::Rectangle::from_aabb(envelope(*r)), i)
                })
                .collect(),
        );
        for (&code, land) in &self.areas {
            layers.push((code, land, MultiPolygon(vec![])));
        }
        let boxes: Vec<_> = layers.iter().map(|(_, g, _)| g.bounding_rect()).collect();
        self.overlaps = layers
            .par_iter()
            .enumerate()
            .map(|(i, (_, land, _))| {
                layers[..i]
                    .iter()
                    .enumerate()
                    .filter(|(j, (_, other, _))| {
                        boxes[i]
                            .zip(boxes[*j])
                            .is_some_and(|(a, b)| a.intersects(&b))
                            && !land.intersection(*other).0.is_empty()
                    })
                    .count()
            })
            .sum();
        if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
            eprintln!("overlap {:?}", start.elapsed());
        }
        layers.par_iter_mut().for_each(|(m, p, margin)| {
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
                        let mut nearby: Vec<_> = index
                            .locate_in_envelope_intersecting(&envelope(bounds))
                            .map(|x| x.data)
                            .collect();
                        nearby.sort_unstable();
                        // Difference is order-sensitive after rounding. Clip large neighbours
                        // outside a padded window; keep the edge away from the output.
                        let pad = Coord { x: 1e-5, y: 1e-5 };
                        let window =
                            geo::Rect::new(bounds.min() - pad, bounds.max() + pad).to_polygon();
                        let mut neighbours = vec![];
                        for i in nearby {
                            let (r, land) = mask[i];
                            if land.exterior().0.len() > 512
                                && (r.width() > bounds.width() * 4.
                                    || r.height() > bounds.height() * 4.)
                            {
                                let local = land.intersection(&window);
                                if !local.0.is_empty() {
                                    neighbours.push(local)
                                }
                            } else {
                                neighbours.push(MultiPolygon(vec![land.clone()]))
                            }
                        }
                        if !neighbours.is_empty() {
                            sea = sea.difference(&dissolve(neighbours));
                        }
                    }
                    if !sea.0.is_empty() {
                        parts.push(sea);
                    }
                }
                *margin = dissolve(parts);
            }
        });
        if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
            eprintln!("buffers {:?}", start.elapsed());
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
    pub fn grid(&self, lg: &[u32], lite: bool) -> Result<Grid> {
        let mut grid = Grid {
            lite,
            cuts: self.cuts,
            overlaps: self.overlaps,
            ..Grid::default()
        };
        let mut jobs = vec![];
        for (&code, land) in &self.areas {
            let m = if code == 0 {
                u16::MAX
            } else if let Ok(i) = lg.binary_search(&code) {
                i.try_into()?
            } else {
                grid.unknown.push(format!("{code:06}"));
                u16::MAX
            };
            jobs.push((m, false, land));
        }
        for (&code, margin) in &self.margins {
            if let Ok(i) = lg.binary_search(&code) {
                jobs.push((i.try_into()?, true, margin))
            }
        }
        // Row-major bands bound the lifetime of clipped pieces. Indexed
        // parallel collection preserves the land/margin and municipality order.
        let jobs: Vec<_> = jobs
            .into_iter()
            .filter_map(|(m, margin, g)| Some((m, margin, g, g.bounding_rect()?)))
            .collect();
        for start in (0..L1_ROWS).step_by(12) {
            let end = (start + 12).min(L1_ROWS);
            let band = start as i64..end as i64;
            let row = |y: f64| ((y * 1e7).round() as i64 - LAT_MIN_E7 as i64) / L1_STEP_E7 as i64;
            let active: Vec<_> = jobs
                .iter()
                .filter(|(_, _, _, b)| row(b.max().y) >= band.start && row(b.min().y) < band.end)
                .collect();
            let maps: Vec<_> = active
                .par_iter()
                .map(|&&(m, margin, shape, _)| {
                    let mut local = Grid::default();
                    local.add(m, margin, shape, band.clone());
                    local.pieces
                })
                .collect();
            for map in maps {
                for (key, values) in map {
                    grid.pieces.entry(key).or_default().extend(values)
                }
            }
            grid.finish()?;
        }
        Ok(grid)
    }
}
type XY = (i64, i64);
type Rings = Vec<Vec<XY>>;
type Piece = (u16, bool, Rings);
fn cross(a: XY, b: XY, c: XY) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}
// Each interior degree-two vertex is removed on both sides or neither.
// Never move a cell seam. A swept triangle must contain no other vertex,
// and no unrelated segment may touch the replacement chord.
fn simplify_cell(parts: &mut [Piece]) {
    use std::collections::BTreeSet;
    let mut seen = BTreeSet::new();
    let mut locked = BTreeSet::new();
    let mut candidates = vec![];
    for (_, _, rings) in parts.iter_mut() {
        for r in rings {
            r.dedup();
            if r.len() > 3 && r.first() == r.last() {
                r.pop();
            }
            for &p in r.iter() {
                if seen.insert(p) {
                    candidates.push(p)
                }
            }
        }
    }
    if candidates.len() > 512 {
        return;
    }
    for p in candidates {
        if locked.contains(&p) || p.0 <= 0 || p.1 <= 0 || p.0 >= 31250 || p.1 >= 31250 {
            continue;
        }
        let mut pair = None;
        let mut count = 0;
        let mut expands = false;
        let mut valid = true;
        for (_, _, rings) in parts.iter() {
            for (idx, r) in rings.iter().enumerate() {
                for (i, &v) in r.iter().enumerate().filter(|(_, v)| **v == p) {
                    if idx != 0 || r.len() <= 3 {
                        valid = false;
                        break;
                    }
                    let a = r[(i + r.len() - 1) % r.len()];
                    let b = r[(i + 1) % r.len()];
                    let ab = (a.min(b), a.max(b));
                    if pair.is_some_and(|old| old != ab) {
                        valid = false;
                        break;
                    }
                    pair = Some(ab);
                    count += 1;
                    let turn = cross(a, v, b);
                    let signed = area(r);
                    expands |= turn != 0 && turn.signum() != signed.signum();
                    if (signed - turn).signum() != signed.signum() {
                        valid = false
                    }
                }
            }
        }
        let Some((a, b)) = pair else { continue };
        if !valid || count > 2 || count == 1 && expands || a == b {
            continue;
        }
        let len = (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2);
        let err = cross(a, b, p);
        // 100 E7 units (~1.1 m), no adjacent removals in this pass.
        if err * err > 10000 * len || (a.0 - p.0) * (b.0 - p.0) + (a.1 - p.1) * (b.1 - p.1) >= 0 {
            continue;
        }
        for (_, _, rings) in parts.iter() {
            for r in rings {
                for (&u, &v) in r.iter().zip(r.iter().cycle().skip(1)) {
                    if u == p || v == p {
                        continue;
                    }
                    if u != a && u != b {
                        let t = [cross(a, b, u), cross(b, p, u), cross(p, a, u)];
                        if t.iter().all(|&x| x >= 0) || t.iter().all(|&x| x <= 0) {
                            valid = false;
                            break;
                        }
                    }
                    if u != a
                        && u != b
                        && v != a
                        && v != b
                        && cross(a, b, u).signum() * cross(a, b, v).signum() <= 0
                        && cross(u, v, a).signum() * cross(u, v, b).signum() <= 0
                    {
                        valid = false;
                        break;
                    }
                }
            }
        }
        if valid {
            locked.extend([a, b]);
            for (_, _, rings) in parts.iter_mut() {
                for r in rings {
                    r.retain(|&v| v != p)
                }
            }
        }
    }
}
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
    lite: bool,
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
    pieces: BTreeMap<usize, Vec<Piece>>,
}
impl Grid {
    fn add(&mut self, m: u16, margin: bool, shape: &Shape, band: std::ops::Range<i64>) {
        for poly in shape {
            let snap = |c: &Coord| {
                (
                    ((c.x * 1e7).round() as i64 - LON_MIN_E7 as i64),
                    ((c.y * 1e7).round() as i64 - LAT_MIN_E7 as i64),
                )
            };
            let Some(b) = poly.bounding_rect() else {
                continue;
            };
            let (x0, y0) = snap(&b.min());
            let (x1, y1) = snap(&b.max());
            let step = i64::from(L1_STEP_E7);
            let first = (y0.max(0) / step).max(band.start);
            let last = ((y1 - 1) / step).min(band.end - 1);
            if first > last {
                continue;
            }
            let p = poly.orient(Direction::Default);
            let rings: Rings = std::iter::once(p.exterior())
                .chain(p.interiors())
                .map(|r| r.0.iter().map(snap).collect())
                .collect();
            for row in first..=last {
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
    }
    fn cell(&mut self, key: usize) -> Result<u32> {
        let Some(mut parts) = self.pieces.remove(&key) else {
            return Ok(0);
        };
        if self.lite {
            simplify_cell(&mut parts);
        }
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

#[test]
fn shared_bend_and_protected_rings() {
    let p = (5010, 5000);
    let a = (5000, 0);
    let b = (5000, 10000);
    let hole = vec![(100, 100), (100, 500), (500, 500), (500, 100)];
    let island = vec![(200, 200), (202, 200), (200, 202)];
    let mut parts = vec![
        (
            1,
            false,
            vec![vec![(0, 0), a, p, b, (0, 10000)], hole.clone()],
        ),
        (2, false, vec![vec![a, (10000, 0), (10000, 10000), b, p]]),
        (3, false, vec![island.clone()]),
    ];
    let mut junction = parts.clone();
    junction.push((4, false, vec![vec![p, (5100, 5100), (5200, 5000)]]));
    simplify_cell(&mut junction);
    assert!(junction[0].2[0].contains(&p));
    simplify_cell(&mut parts);
    for (_, _, rings) in &parts[..2] {
        assert!(!rings[0].contains(&p));
        assert!(rings[0].contains(&a) && rings[0].contains(&b));
    }
    assert_eq!(parts[0].2[1], hole);
    assert_eq!(parts[2].2[0], island);
}

#[test]
fn neighbouring_land_is_mask_only() {
    let dir = std::env::temp_dir().join(format!("mask-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let feature = |code: &str, x: f64, y: f64| json!({"properties":{"N03_007":code},"geometry":{"type":"Polygon","coordinates":[[[x,35.0],[y,35.0],[y,35.01],[x,35.01],[x,35.0]]]}});
    let geo = json!({"features":[feature("14101",139.,139.01),feature("14104",139.01,139.02)]});
    fs::write(dir.join("boundary.geojson"), geo.to_string()).unwrap();
    let land = Land::load(
        &dir,
        &json!({"mask_outside_municipalities":true}),
        &[141011],
    )
    .unwrap()
    .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(land.areas.len(), 1);
    assert!(!land.contains(141011, 35.005, 139.01015));
    assert!(land.contains(141011, 35.005, 138.99985));
}

// Only the small two-level index is resident during the address join.
// Read cell geometry from the finished section, never from the original Land.
pub(super) struct Lookup {
    codes: Vec<u32>,
    l1: Vec<u32>,
    l2: Vec<u32>,
    geometry: Vec<u8>,
}
impl Lookup {
    pub fn new(dir: &Path, grid: Grid, codes: Vec<u32>) -> Result<Self> {
        // Audit every ABR point, including repeated accesses to mixed cells.
        let geometry = fs::read(dir.join("BoundaryGeom"))?;
        Ok(Self {
            codes,
            l1: grid.l1,
            l2: grid.l2,
            geometry,
        })
    }
    fn read<T: Pod>(&self, col: usize, index: u32) -> Result<T> {
        let width = size_of::<T>();
        let start = (index as usize)
            .checked_mul(width)
            .ok_or("geometry overflow")?;
        column_bytes::<T>(&self.geometry, col)?
            .get(start..)
            .and_then(|b| b.get(..width))
            .map(bytemuck::pod_read_unaligned)
            .ok_or_else(|| "geometry index out of range".into())
    }
    pub fn contains(&mut self, code: u32, lat: f64, lon: f64) -> Result<bool> {
        let x = (lon * 1e7).round() as i32 - LON_MIN_E7;
        let y = (lat * 1e7).round() as i32 - LAT_MIN_E7;
        if !(0..LON_MAX_E7 - LON_MIN_E7).contains(&x) || !(0..LAT_MAX_E7 - LAT_MIN_E7).contains(&y)
        {
            return Ok(false);
        }
        let m = self
            .codes
            .binary_search(&code)
            .map_err(|_| "unknown municipality")?;
        let mut tag = self.l1[(y / L1_STEP_E7) as usize * L1_COLS + (x / L1_STEP_E7) as usize];
        if tag & TAG_MASK == TAG_MIXED {
            tag = self.l2[(tag & !TAG_MASK) as usize * 256
                + ((y / L2_STEP_E7 % 16) * 16 + x / L2_STEP_E7 % 16) as usize];
        }
        if tag & TAG_MASK != TAG_MIXED {
            return Ok(tag & TAG_MASK == TAG_INLAND && tag as u16 as usize == m);
        }
        let cell: BoundaryCellHeader = self.read(0, tag & !TAG_MASK)?;
        let (x, y) = ((x % L2_STEP_E7) as i64, (y % L2_STEP_E7) as i64);
        'poly: for i in 0..cell.poly_count {
            let p: BoundaryPolyHeader = self.read(1, cell.poly_offset + i as u32)?;
            if p.muni_idx as usize != m {
                continue;
            }
            for j in 0..p.ring_count {
                let r: BoundaryRing = self.read(2, p.ring_offset + j as u32)?;
                let mut inside = false;
                let mut a: VertexI16 = self.read(3, r.vertex_offset + r.vertex_count as u32 - 1)?;
                for k in 0..r.vertex_count {
                    let b: VertexI16 = self.read(3, r.vertex_offset + k as u32)?;
                    let (ax, ay, bx, by) = (
                        a.dx_e7 as i64,
                        a.dy_e7 as i64,
                        b.dx_e7 as i64,
                        b.dy_e7 as i64,
                    );
                    let cross = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
                    if cross == 0
                        && (ax.min(bx)..=ax.max(bx)).contains(&x)
                        && (ay.min(by)..=ay.max(by)).contains(&y)
                    {
                        return Ok(true);
                    }
                    if (ay > y) != (by > y) && (cross > 0) == (by > ay) {
                        inside = !inside
                    }
                    a = b;
                }
                if inside == (r.is_hole != 0) {
                    continue 'poly;
                }
            }
            if p.ring_count != 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
