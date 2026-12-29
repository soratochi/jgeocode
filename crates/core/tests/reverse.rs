#![cfg(feature = "reverse")]
use jgeocode_core::*;
use jgeocode_format::{RevMuniIndex, RevPoint, SectionKind::*, column};
use serde_json::Value;
const DIR: &str = "../../eval/fixtures/reverse_dict";
fn build(lite: bool) -> Vec<u8> {
    jgeocode_builder::build_profile(DIR, lite, None)
        .unwrap()
        .bytes
}
#[test]
fn golden() {
    for lite in [false, true] {
        let bytes = build(lite);
        assert_eq!(bytes, build(lite));
        let d = Dict::open_verified(&bytes).unwrap();
        for line in include_str!("../../../eval/datasets/reverse_golden.jsonl").lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            if v["lite"] != lite {
                continue;
            }
            let o = &v["options"];
            let r = d
                .try_reverse(
                    v["lat"].as_f64().unwrap(),
                    v["lon"].as_f64().unwrap(),
                    ReverseOptions {
                        max_distance_m: o["max_distance_m"].as_f64().unwrap() as f32,
                        allow_coastal_margin: o["allow_coastal_margin"].as_bool().unwrap(),
                        allow_municipality_only: o["allow_municipality_only"].as_bool().unwrap(),
                    },
                )
                .unwrap();
            let status = match &r.status {
                ReverseStatus::Resolved(a) => {
                    assert_eq!(v["expected_lg_codes"][0], a.lg_code.to_string(), "{line}");
                    if lite {
                        assert_eq!(a.match_level, MatchLevel::Town)
                    }
                    if v["category"] == "R01" {
                        assert_eq!(a.distance_m, Some(0.))
                    }
                    if v["category"] == "R07" {
                        assert_eq!(a.match_level, MatchLevel::Municipality);
                        assert!(a.distance_m.is_none() && a.matched_coord.is_none())
                    }
                    if v["category"] == "R08" {
                        assert_eq!(a.rsdt_num, Some(1))
                    }
                    "Resolved"
                }
                ReverseStatus::SeaOrOutside => "SeaOrOutside",
                ReverseStatus::OutOfRadius {
                    lg_code: 304271, ..
                } => "OutOfRadius",
                ReverseStatus::UndeterminedArea => "UndeterminedArea",
                _ => panic!("{r:?}"),
            };
            assert_eq!(v["expected_status"], status, "{line}");
            for (key, expected) in [("required_warnings", true), ("forbidden_warnings", false)] {
                for w in v[key].as_array().unwrap() {
                    assert_eq!(
                        r.warnings.iter_names().any(|(n, _)| n == w),
                        expected,
                        "{line}"
                    )
                }
            }
        }
        for (a, b) in [(f64::NAN, 139.), (35., f64::INFINITY)] {
            assert!(matches!(
                d.reverse(a, b, Default::default()).status,
                ReverseStatus::InvalidInput
            ))
        }
    }
}
#[test]
fn r08_brute_force() {
    let bytes = build(false);
    let d = Dict::open_verified(&bytes).unwrap();
    let s = d.section(RevPoints).unwrap();
    let index = column::<RevMuniIndex>(s, 0).unwrap();
    let points = column::<RevPoint>(s, 2).unwrap();
    assert!(index.iter().any(|i| i.tree_height >= 3));
    let mut count = 0;
    let mut seed = 7123u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 4294967296.
    };
    for (m, (y, x, h, w)) in [
        (35.65, 139.65, 0.08, 0.08),
        (27.100011, 142.200011, 0.000018, 0.000018),
        (33.9, 135.9, 0.05, 0.05),
        (33.93, 130.93, 0.01, 0.01),
        (33.93, 130.941, 0.01, 0.009),
    ]
    .into_iter()
    .enumerate()
    {
        let i = index.get(m).unwrap();
        let start = i.point_offset as usize;
        let pts = points.get(start..start + i.point_count as usize).unwrap();
        for _ in 0..1000 {
            let lat = y + h * random();
            let lon = x + w * random();
            let phi = lat.to_radians();
            let e = 0.00669438002290;
            let z = 1. - e * phi.sin().powi(2);
            let scale = 6378137. * 1e-7f64.to_radians() / z.sqrt();
            let ky = scale * (1. - e) / z;
            let kx = scale * phi.cos();
            let (sq, p) = pts
                .iter()
                .map(|p| {
                    let dy = (p.lat_e7 as f64 - (lat * 1e7).round()) * ky;
                    let dx = (p.lon_e7 as f64 - (lon * 1e7).round()) * kx;
                    (dx * dx + dy * dy, p)
                })
                .min_by(|(a, p), (b, q)| a.total_cmp(b).then(p.ref_id.cmp(&q.ref_id)))
                .unwrap();
            for radius in [100., 12000., f32::INFINITY] {
                let r = d
                    .try_reverse(
                        lat,
                        lon,
                        ReverseOptions {
                            max_distance_m: radius,
                            allow_municipality_only: false,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                match r.status {
                    ReverseStatus::SeaOrOutside
                        if m == 0
                            && (35.701..35.704).contains(&lat)
                            && (139.701..139.704).contains(&lon) =>
                    {
                        continue;
                    }
                    ReverseStatus::OutOfRadius { muni_idx, .. } => {
                        assert_eq!(muni_idx as usize, m);
                        assert!(sq > (radius as f64).powi(2))
                    }
                    ReverseStatus::Resolved(a) => {
                        assert_eq!(a.muni_idx as usize, m);
                        assert_eq!(a.distance_m, Some(sq.sqrt() as f32));
                        assert!(sq <= (radius as f64).powi(2));
                        assert_eq!(a.rsdt_num.unwrap() - 1 + i.point_offset, p.ref_id);
                        assert_eq!(a.block_num, Some(1));
                        assert_eq!(a.town_idx, Some(m as u32))
                    }
                    _ => panic!("{lat} {lon} {r:?}"),
                }
                count += 1;
            }
        }
    }
    assert!(count > 14900);
    println!("{count} comparisons")
}

#[test]
fn reject_resealed_corruption() {
    use jgeocode_format::{ProfileFlags, SubHeader, inspect, seal};
    let bytes = build(false);
    let (header, dir) = inspect(&bytes, true).unwrap();
    let offset = |kind| {
        dir.iter()
            .find(|e| e.section_id == kind as u16)
            .unwrap()
            .offset as usize
    };
    let column_start = |kind, i| {
        let off = offset(kind);
        let h: &SubHeader = bytemuck::from_bytes(bytes.get(off..off + 64).unwrap());
        off + *h.offsets.get(i).unwrap() as usize
    };
    let tree = column_start(RevPoints, 1);
    let index = column_start(RevPoints, 0);
    let mut mutations = vec![
        (offset(GridL1) + 32, 1u32.to_le_bytes().to_vec()),
        (
            column_start(GridL1, 0),
            0xbfffffffu32.to_le_bytes().to_vec(),
        ),
        (
            column_start(GridL2, 0),
            0xbfffffffu32.to_le_bytes().to_vec(),
        ),
        (
            column_start(BoundaryGeom, 3),
            31501i16.to_le_bytes().to_vec(),
        ),
        (index + 4, 9u16.to_le_bytes().to_vec()),
        (tree + 20, 17u16.to_le_bytes().to_vec()),
        (
            column_start(RevPoints, 2) + 8,
            u32::MAX.to_le_bytes().to_vec(),
        ),
    ];
    let root = u32::from_le_bytes(bytes.get(index..index + 4).unwrap().try_into().unwrap());
    mutations.push((tree + 24 * root as usize + 16, root.to_le_bytes().to_vec()));
    for kind in [GridL1, GridL2] {
        let illegal = jgeocode_format::TAG_INLAND | jgeocode_format::CELL_FLAG_MARGIN | 65535;
        mutations.push((column_start(kind, 0), illegal.to_le_bytes().to_vec()));
    }
    mutations.push((column_start(BoundaryGeom, 1), vec![255, 255, 1, 0]));
    for i in [tree, tree + 24 * root as usize] {
        mutations.push((
            i,
            [i32::MIN, i32::MIN, i32::MAX, i32::MAX]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect(),
        ))
    }
    let off = offset(BoundaryGeom);
    mutations.push((off + 4, bytes.get(off..off + 4).unwrap().to_vec()));
    for (i, data) in mutations {
        let mut bad = bytes.clone();
        bad.get_mut(i..i + data.len())
            .unwrap()
            .copy_from_slice(&data);
        seal(&mut bad, header).unwrap();
        assert!(Dict::open_verified(&bad).is_err(), "offset {i}");
        if i == index + 4 {
            assert!(
                Dict::open(&bad)
                    .unwrap()
                    .try_reverse(35.6895, 139.6917, Default::default())
                    .is_err()
            )
        }
    }
    let mut bad = bytes.clone();
    let mut h = header;
    h.profile_flags &= !ProfileFlags::HAS_REV.bits();
    seal(&mut bad, h).unwrap();
    assert!(Dict::open_verified(&bad).is_err())
}

#[test]
fn lite_layout_and_coincident_towns() {
    use jgeocode_format::{ProfileFlags, inspect, seal};
    use std::{fs, path::Path};
    let dir = std::env::temp_dir().join(format!("lite-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let src = Path::new(DIR);
    fs::copy(src.join("boundary.geojson"), dir.join("boundary.geojson")).unwrap();
    let mut meta: Value =
        serde_json::from_slice(&fs::read(src.join("source.json")).unwrap()).unwrap();
    meta["poly_fiscal_year"] = 2026.into();
    meta["isj_fiscal_year"] = 2025.into();
    fs::write(dir.join("source.json"), meta.to_string()).unwrap();
    let csv = fs::read_to_string(src.join("abr.csv")).unwrap();
    let extra = csv
        .lines()
        .nth(1)
        .unwrap()
        .replace(",1,試験町,", ",2,別町,");
    fs::write(
        dir.join("abr.csv"),
        format!("{}\n{extra}\n", csv.trim_end()),
    )
    .unwrap();
    let bytes = jgeocode_builder::build_profile(&dir, true, None)
        .unwrap()
        .bytes;
    fs::remove_dir_all(dir).unwrap();
    let (mut h, entries) = inspect(&bytes, true).unwrap();
    assert_eq!((h.isj_fiscal_year, h.poly_fiscal_year), (2025, 2026));
    assert_eq!(h.profile_flags, ProfileFlags::HAS_REV.bits());
    for k in [BlockSoA, RsdtSoA, CoordOverflow, RevPoints] {
        assert!(!entries.iter().any(|e| e.section_id == k as u16));
    }
    let idx = entries
        .iter()
        .position(|e| e.section_id == TownLatIndex as u16)
        .unwrap();
    let off = entries[idx].offset as usize;
    let pos = off + u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap()) as usize;
    let mut wrong = bytes.clone();
    wrong.swap(pos, pos + 2);
    seal(&mut wrong, h).unwrap();
    assert!(Dict::open(&wrong).is_err() && Dict::open_verified(&wrong).is_err());
    let mut old = bytes.clone();
    old[64 + 32 * idx..66 + 32 * idx].copy_from_slice(&500u16.to_le_bytes());
    seal(&mut old, h).unwrap();
    let linear = Dict::open_verified(&old).unwrap();
    let d = Dict::open_verified(&bytes).unwrap();
    for y in [35.6894, 35.6895, 35.6896] {
        for r in [0., 500., 5000., f32::INFINITY] {
            let o = ReverseOptions {
                max_distance_m: r,
                ..Default::default()
            };
            let a = d.try_reverse(y, 139.6917, o).unwrap();
            let b = linear.try_reverse(y, 139.6917, o).unwrap();
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
        }
    }
    let r = d
        .try_reverse(35.6895, 139.6917, Default::default())
        .unwrap();
    assert!(
        r.warnings
            .contains(ReverseWarningFlags::COINCIDENT_POINTS_EXIST)
    );
    assert!(matches!(r.status,ReverseStatus::Resolved(a) if a.machiaza_id==Some(MachiazaId(1))));
    drop(d);
    let mut bad = bytes;
    h.profile_flags |= ProfileFlags::HAS_BLOCK.bits();
    seal(&mut bad, h).unwrap();
    assert!(Dict::open(&bad).is_err() && Dict::open_verified(&bad).is_err());
}
