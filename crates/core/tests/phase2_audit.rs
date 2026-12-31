#![cfg(feature = "reverse")]
use jgeocode_builder::{Build, build};
use jgeocode_core::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf, Vec<Value>);
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
impl Fixture {
    fn new(label: &str) -> Self {
        let p = std::env::temp_dir().join(format!("audit2-{}-{label}", std::process::id()));
        fs::create_dir(&p).unwrap();
        let mut f = Self(p, vec![]);
        f.file(
            "mt_city",
            "lg_code,pref,city,ward
131016,東京都,千代田区,
131041,東京都,新宿区,
",
        );
        f
    }
    fn file(&mut self, k: &str, csv: &str) {
        let file = format!("{k}.csv");
        fs::write(self.0.join(&file), csv).unwrap();
        self.1.push(json!({"file":file,"kind":k,"url":"https://example.org/sample","snapshot":20260101,"sha256":format!("{:x}",Sha256::digest(csv.as_bytes()))}))
    }
    fn towns(&mut self, rows: &str) {
        self.file(
            "mt_town",
            &format!("lg_code,machiaza_id,oaza_cho,chome,koaza,rsdt_addr_flg\n{rows}"),
        )
    }
    fn run(&self, features: Vec<Value>, radius: u32) -> Build {
        fs::write(self.0.join("source.json"),json!({"name":"sample","url":"https://example.org","snapshot":20260101,"license":"MIT","processing":"synthetic","coastal_margin_m":radius,"files":self.1}).to_string()).unwrap();
        fs::write(
            self.0.join("boundary.geojson"),
            json!({"type":"FeatureCollection","features":features}).to_string(),
        )
        .unwrap();
        build(&self.0).unwrap()
    }
}
fn rect(code: &str, x: f64, y: f64, size: f64) -> Value {
    json!({"type":"Feature","properties":{"N03_007":code},"geometry":{"type":"Polygon","coordinates":[[[x,y],[x+size,y],[x+size,y+size],[x,y+size],[x,y]]]}})
}
fn base() -> Value {
    rect("13101", 139.65, 35.65, 0.05)
}
fn hit<'a>(d: &Dict<'_>, s: &'a str) -> ResolvedAddress<'a> {
    let r = d.try_forward(s).unwrap();
    let GeocodeStatus::Resolved(a) = r.status else {
        panic!("{r:?}")
    };
    a
}
#[test]
fn parcel_digits_can_overlap_a_town_suffix() {
    let mut f = Fixture::new("digits");
    f.towns("131016,0000001,試験３,,,0\n131016,0000002,試験３５,,,0");
    f.file(
        "mt_parcel",
        "lg_code,machiaza_id,prc_id,prc_num1\n131016,0000002,P1,7",
    );
    let built = f.run(vec![base()], 0);
    let d = Dict::open_verified(&built.bytes).unwrap();
    let GeocodeStatus::Ambiguous(a) = d.try_forward("千代田区試験３57番地").unwrap().status
    else {
        panic!()
    };
    assert_eq!(a.total_candidate_count, 2);
    for id in [1, 2] {
        assert!(
            a.candidates
                .iter()
                .any(|c| c.resolved.machiaza_id == Some(MachiazaId(id)))
        );
    }
    assert_eq!(hit(&d, "千代田区試験３５").machiaza_id, Some(MachiazaId(2)));
    assert_eq!(
        hit(&d, "千代田区試験３ 57番地").machiaza_id,
        Some(MachiazaId(1))
    );
}
#[test]
fn standalone_town_prefix_keeps_its_name() {
    let mut f = Fixture::new("prefix");
    f.towns("131016,0000001,大字,,,1\n131016,0000002,字,,,1");
    let built = f.run(vec![base()], 0);
    let d = Dict::open_verified(&built.bytes).unwrap();
    for (name, id) in [("千代田区大字", 1), ("千代田区字", 2)] {
        assert_eq!(hit(&d, name).machiaza_id, Some(MachiazaId(id)));
    }
    assert_eq!(hit(&d, "千代田区").match_level, MatchLevel::Municipality);
}
#[test]
fn overlapping_l1_and_empty_municipality() {
    let mut f = Fixture::new("grid");
    f.towns("131016,0000001,本町,,,1");
    let single = f.run(vec![base()], 0);
    assert_eq!(single.audit["spatial"]["grid_l1"]["boundary"], 0.0);
    let mut features = vec![
        base(),
        rect("13104", 139.6999, 35.6999, 0.01),
        rect("13000", 139.8, 35.7, 0.01),
        rect("13108", 139.9, 35.7, 0.01),
    ];
    let a = f.run(features.clone(), 0);
    features.reverse();
    assert_eq!(a.bytes, f.run(features, 0).bytes);
    assert_eq!(a.audit["spatial"]["overlapping_municipality_pairs"], 1);
    assert_eq!(a.audit["spatial"]["unknown_lg_codes"], json!(["131083"]));
    let d = Dict::open_verified(&a.bytes).unwrap();
    for (y, x, code) in [
        (35.675, 139.675, 131016),
        (35.69995, 139.69995, 131016),
        (35.705, 139.705, 131041),
    ] {
        assert!(
            matches!(d.reverse(y,x,Default::default()).status,ReverseStatus::Resolved(m) if m.lg_code==code&&m.match_level==MatchLevel::Municipality)
        )
    }
    for x in [139.805, 139.905] {
        assert!(matches!(
            d.reverse(35.705, x, Default::default()).status,
            ReverseStatus::UndeterminedArea
        ))
    }
}
#[test]
fn distinct_ids_same_key() {
    let mut f = Fixture::new("ids");
    f.towns(
        "131016,0000001,本町,,,1
131016,0000002,山町,,,0",
    );
    f.file(
        "mt_rsdtdsp_blk",
        "lg_code,machiaza_id,blk_id,blk_num
131016,0000001,B,1",
    );
    f.file(
        "mt_rsdtdsp_rsdt",
        "lg_code,machiaza_id,blk_id,rsdt_id,rsdt_num,rsdt_num2
131016,0000001,B,H3,1,
131016,0000001,B,H2,1,
131016,0000001,B,H1,1,
131016,0000001,B,H0,1,
131016,0000001,B,H4,1048576,
131016,0000001,B,H5,2,4096",
    );
    f.file(
        "mt_rsdtdsp_rsdt_pos",
        "lg_code,machiaza_id,blk_id,rsdt_id,rep_lat,rep_lon
131016,0000001,B,H1,35.67,139.67
131016,0000001,B,H2,35.67,139.67
131016,0000001,B,H3,35.66,139.66",
    );
    f.file(
        "mt_parcel",
        "lg_code,machiaza_id,prc_id,prc_num1
131016,0000002,P2,01
131016,0000002,P1,1",
    );
    let a = f.run(vec![base()], 0);
    assert_eq!(a.bytes, f.run(vec![base()], 0).bytes);
    for (key, v) in [
        ("rsdt", 1),
        ("blocks", 2),
        ("merged_same_coord", 1),
        ("merged_different_coord", 1),
        ("merged_missing_coord", 2),
        ("rsdt_primary_overflow", 1),
        ("rsdt_sub_overflow", 1),
    ] {
        assert_eq!(a.audit["stats"][key], v, "{key}")
    }
    let d = Dict::open_verified(&a.bytes).unwrap();
    assert_eq!(hit(&d, "千代田区本町1-1").coord.unwrap().lat_e7, 356700000);
    assert!(
        d.reverse(35.67, 139.67, Default::default())
            .warnings
            .contains(ReverseWarningFlags::COINCIDENT_POINTS_EXIST)
    );
}
#[test]
fn structured_chome_and_aliases() {
    let mut f = Fixture::new("chome");
    f.towns(
        "131016,0000001,第二,十丁目,,1
131016,0000002,第一,一丁目,,1
131016,0000003,大字本町,二丁目,,1
131016,0000004,桜ヶ丘,二丁目,,1
131041,0000001,大字第二,十丁目,,1",
    );
    f.file(
        "mt_rsdtdsp_blk",
        "lg_code,machiaza_id,blk_id,blk_num
131016,0000003,B,1
131016,0000002,C,1",
    );
    f.file(
        "mt_rsdtdsp_blk_pos",
        "lg_code,machiaza_id,blk_id,rep_lat,rep_lon
131016,0000002,C,35.67,139.67",
    );
    f.file(
        "isj_town",
        "市区町村コード,大字町丁目名,緯度,経度
13101,第20丁目,35.67,139.67
13104,第20丁目,35.72,139.72
13101,第一1丁目,35.67,139.67",
    );
    let a = f.run(vec![base(), rect("13104", 139.71, 35.71, 0.02)], 0);
    let d = Dict::open_verified(&a.bytes).unwrap();
    for s in ["千代田区第二十丁目", "新宿区大字第二十丁目"] {
        assert!(hit(&d, s).coord.is_none())
    }
    assert_eq!(
        hit(&d, "千代田区第一一丁目").coord_source,
        CoordSource::IsjSupplement
    );
    assert_eq!(hit(&d, "千代田区桜ケ丘2丁目").match_level, MatchLevel::Town);
    for s in [
        "千代田区本町二丁目1",
        "千代田区本町2丁目1",
        "千代田区本町2-1",
    ] {
        assert_eq!(hit(&d, s).match_level, MatchLevel::Block);
        assert!(
            d.geocode(s)
                .warnings
                .contains(WarningFlags::OAZA_OMITTED | WarningFlags::ALIAS_MATCHED),
            "{s}"
        )
    }
}
#[test]
fn supplement_only_after_match() {
    let mut f = Fixture::new("coast");
    f.towns(
        "131016,0000001,甲町,,,1
131016,0000002,乙町,,,1
131016,0000003,丙町,,,1
131016,0000004,丁町,,,1
131016,0000005,戊町,,,1",
    );
    f.file(
        "mt_town_pos",
        "lg_code,machiaza_id,rep_lat,rep_lon
131016,0000001,35.67,139.7001",
    );
    f.file(
        "mt_rsdtdsp_blk",
        "lg_code,machiaza_id,blk_id,blk_num
131016,0000002,B,1
131016,0000003,C,1",
    );
    f.file(
        "mt_rsdtdsp_blk_pos",
        "lg_code,machiaza_id,blk_id,rep_lat,rep_lon
131016,0000002,B,35.67,139.69
131016,0000003,C,35.67,139.69",
    );
    f.file(
        "isj_town",
        "市区町村コード,大字町丁目名,緯度,経度
13101,甲町,35,140
13101,乙町,35.67,139.70
13101,丙町,35.67,139.7001
13101,丁町,35.67,139.71
13101,戊町,35.67,139.75
13101,外町,1,1",
    );
    let a = f.run(vec![base(), rect("13104", 139.709, 35.66, 0.01)], 25);
    assert_eq!(a.quarantine.len(), 2, "{:?}", a.quarantine);
    assert!(
        a.quarantine
            .iter()
            .all(|v| v["kind"] == "isj_town" && v["reason"] == "polygon")
    );
    let d = Dict::open_verified(&a.bytes).unwrap();
    assert_eq!(hit(&d, "千代田区甲町").coord_source, CoordSource::AbrTown);
    for s in ["千代田区乙町", "千代田区丙町"] {
        assert_eq!(hit(&d, s).coord_source, CoordSource::IsjSupplement)
    }
}

#[test]
fn channel_sweep() {
    let mut f = Fixture::new("channel");
    f.towns("131016,0000001,北岸,,,1\n131041,0000001,南岸,,,1");
    let shore = |t: f64| 35.6515 + 0.0012 * (t * std::f64::consts::TAU).sin();
    let side = |north: bool| {
        let mut pts: Vec<_> = (0..=40)
            .map(|i| {
                let t = i as f64 / 40.;
                json!([
                    139.745 + t * 0.015,
                    shore(t) + if north { 0.000135 } else { -0.000135 }
                ])
            })
            .collect();
        let y = if north { 35.697 } else { 35.606 };
        for i in (0..=1500).rev() {
            let x = 139.745 + i as f64 * 0.015 / 1500.;
            pts.push(json!([x, y + if i % 2 == 0 { 0. } else { 0.00005 }]));
        }
        pts.push(pts.first().unwrap().clone());
        json!({"type":"Feature","properties":{"lg_code":if north{131016}else{131041}},"geometry":{"type":"Polygon","coordinates":[pts]}})
    };
    let b = f.run(vec![side(true), side(false)], 25);
    let d = Dict::open_verified(&b.bytes).unwrap();
    use jgeocode_format::{
        BoundaryCellHeader, BoundaryPolyHeader, BoundaryRing, SectionKind::*, TAG_MASK, TAG_MIXED,
        VertexI16, column,
    };
    let geom = d.section(BoundaryGeom).unwrap();
    let cells = column::<BoundaryCellHeader>(geom, 0).unwrap();
    let polys = column::<BoundaryPolyHeader>(geom, 1).unwrap();
    let rings = column::<BoundaryRing>(geom, 2).unwrap();
    let verts = column::<VertexI16>(geom, 3).unwrap();
    let l1 = column::<u32>(d.section(GridL1).unwrap(), 0).unwrap();
    let l2 = column::<u32>(d.section(GridL2).unwrap(), 0).unwrap();
    let mut max = 0;
    for i in 1..200 {
        let t = i as f64 / 200.;
        let x = ((139.745 + t * 0.015) * 1e7).round() as usize - 1220000000;
        for j in 0..241 {
            let y = (shore(t) * 1e7).round() as usize - 200000000 + j - 120;
            let top = *l1.get(y / 500000 * 640 + x / 500000).unwrap();
            assert_eq!(top & TAG_MASK, TAG_MIXED);
            let sub = *l2
                .get((top & !TAG_MASK) as usize * 256 + y / 31250 % 16 * 16 + x / 31250 % 16)
                .unwrap();
            assert_eq!(sub & TAG_MASK, TAG_MIXED);
            let c = cells.get((sub & !TAG_MASK) as usize).unwrap();
            let mut owners = 0;
            let mut count = 0;
            for p in polys
                .iter()
                .skip(c.poly_offset as usize)
                .take(c.poly_count as usize)
            {
                let mut hit = true;
                for r in rings
                    .iter()
                    .skip(p.ring_offset as usize)
                    .take(p.ring_count as usize)
                {
                    let v = verts
                        .iter()
                        .skip(r.vertex_offset as usize)
                        .take(r.vertex_count as usize);
                    count += r.vertex_count as usize;
                    let mut inside = false;
                    for (a, b) in v.clone().zip(v.cycle().skip(1)) {
                        let (u, w) = (a.dx_e7 as f64, a.dy_e7 as f64);
                        let (s, z) = (b.dx_e7 as f64, b.dy_e7 as f64);
                        let (px, py) = ((x % 31250) as f64, (y % 31250) as f64);
                        if (w > py) != (z > py) && px < u + (s - u) * (py - w) / (z - w) {
                            inside = !inside
                        }
                    }
                    if inside == (r.is_hole != 0) {
                        hit = false;
                        break;
                    }
                }
                owners += usize::from(hit)
            }
            max = max.max(count);
            assert_eq!(owners, 1, "i={i}, j={j}")
        }
    }
    assert!(max < 1000, "{max}");
}

#[test]
fn abr_outliers_are_never_anchors() {
    let mut f = Fixture::new("outside-abr");
    f.towns(
        "131016,0000001,甲町,,,1
131016,0000002,乙町,,,1
131016,0000003,丙町,,,1",
    );
    f.file(
        "mt_town_pos",
        "lg_code,machiaza_id,rep_lat,rep_lon
131016,0000001,35.67,139.67
131016,0000003,35.67,140.67",
    );
    f.file(
        "mt_rsdtdsp_blk",
        "lg_code,machiaza_id,blk_id,blk_num
131016,0000001,A,1
131016,0000001,B,2
131016,0000001,C,3
131016,0000002,D,4",
    );
    f.file(
        "mt_rsdtdsp_blk_pos",
        "lg_code,machiaza_id,blk_id,rep_lat,rep_lon
131016,0000001,A,35.67,140.67
131016,0000002,D,35.67,139.7001",
    );
    f.file(
        "isj_block",
        "都道府県名,市区町村名,大字・町丁目名,街区符号・地番,緯度,経度,住居表示フラグ
東京都,千代田区,甲町,2,35.67,139.671,1
東京都,千代田区,甲町,3,35.67,139.709,1",
    );
    f.file(
        "isj_town",
        "市区町村コード,大字町丁目名,緯度,経度
13101,乙町,35.67,139.67",
    );
    let a = f.run(vec![base(), rect("13104", 139.70, 35.66, 0.01)], 25);
    let path = f.0.join("source.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    spec["quarantine_outside_abr_coords"] = json!(true);
    fs::write(path, spec.to_string()).unwrap();
    let b = build(&f.0).unwrap();
    for (build, quarantined) in [(&a, false), (&b, true)] {
        let st = &build.audit["stats"];
        assert_eq!(st["abr_outside_muni_town"], 1);
        assert_eq!(st["abr_outside_muni_block"], 2);
        assert_eq!(st["isj_supplements_town_rep_only"], 1);
        assert_eq!(st["quarantine_reasons"]["polygon"], 1);
        assert_eq!(st["isj_supplements_no_abr_ref"], 1);
        assert_eq!(
            build
                .quarantine
                .iter()
                .filter(|r| r["reason"] == "abr_polygon")
                .count(),
            if quarantined { 3 } else { 0 }
        );
        let d = Dict::open_verified(&build.bytes).unwrap();
        assert_eq!(
            hit(&d, "千代田区甲町2").coord_source,
            CoordSource::IsjSupplement
        );
        assert_eq!(hit(&d, "千代田区甲町1").coord.is_none(), quarantined);
        assert_eq!(hit(&d, "千代田区丙町").coord.is_none(), quarantined);
    }
}
