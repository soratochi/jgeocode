use jgeocode_builder::build;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
#[test]
fn manifest_and_conflicts() {
    let sample = std::path::Path::new("../../eval/fixtures/abr_isj_sample");
    let dir = std::env::temp_dir().join(format!("jgeocode-input-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for e in fs::read_dir(sample).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    let manifest = dir.join("source.json");
    let mut src: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let write = |s: &Value| fs::write(&manifest, serde_json::to_vec(s).unwrap()).unwrap();
    for (field, value) in [
        ("url", json!("http://example.invalid/source.csv")),
        ("sha256", json!("00")),
        ("snapshot", json!(20260230)),
    ] {
        let mut bad = src.clone();
        bad["files"][0][field] = value;
        write(&bad);
        assert!(build(&dir).is_err(), "{field}");
    }
    src["margin_km"] = json!(500);
    write(&src);
    let result = build(&dir).unwrap();
    assert_eq!(result.audit["stats"]["isj_supplements"], 4);
    assert_eq!(result.audit["stats"]["isj_deleted"], 1);
    let block = dir.join("isj_block.csv");
    let original_block = fs::read_to_string(&block).unwrap();
    for (header, valid) in [
        ("大字・丁目名", true),
        ("大字・丁目名,大字・町丁目名", false),
    ] {
        let csv = original_block.replace("大字・町丁目名", header);
        let (encoded, _, errors) = encoding_rs::SHIFT_JIS.encode(&csv);
        assert!(!errors);
        let mut actual = src.clone();
        actual["isj_fiscal_year"] = json!(2025);
        actual["poly_fiscal_year"] = json!(2026);
        let file = actual["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["kind"] == "isj_block")
            .unwrap();
        file["encoding"] = json!("Shift_JIS");
        file["sha256"] = json!(format!("{:x}", Sha256::digest(&encoded)));
        fs::write(&block, encoded).unwrap();
        write(&actual);
        if valid {
            let built = build(&dir).unwrap();
            assert_eq!(built.audit["stats"], result.audit["stats"]);
            assert_eq!(&built.bytes[28..30], &2025u16.to_le_bytes());
            assert_eq!(&built.bytes[30..32], &2026u16.to_le_bytes());
        } else {
            assert!(
                build(&dir)
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("invalid headers")
            );
        }
    }
    fs::write(&block, original_block).unwrap();
    let mut changed = src.clone();
    let pos = changed["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["kind"] == "mt_rsdtdsp_blk_pos")
        .unwrap();
    let path = dir.join(pos["file"].as_str().unwrap());
    let original = fs::read(&path).unwrap();
    let mut data = original.clone();
    data.extend_from_slice(b"141011,0000001,B2,35.1,139\n141011,0000001,B2,35,139\n");
    pos["sha256"] = json!(format!("{:x}", Sha256::digest(&data)));
    fs::write(&path, data).unwrap();
    write(&changed);
    assert!(build(&dir).is_err());
    changed["omit_ambiguous_positions"] = json!(true);
    write(&changed);
    assert_eq!(
        build(&dir).unwrap().audit["stats"]["ambiguous_position_ids"],
        1
    );
    fs::write(path, original).unwrap();
    for (name, extra) in [
        ("mt_city", "141011,別県,,例示市,中央区,20200101,"),
        ("mt_town", "141011,0000001,朝町,一丁目,,0"),
        ("mt_rsdtdsp_blk", "141011,0000001,B1,7"),
        ("mt_rsdtdsp_rsdt", "141011,0000001,B1,H1,,2,"),
        ("mt_parcel", "141011,0000002,P1,4,12,"),
        ("mt_town_pos", "141011,0000002,35.2,139.1"),
        ("mt_town", "141012,0000001,朝町,一丁目,,0"),
    ] {
        let mut changed = src.clone();
        let file = changed["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["kind"] == name)
            .unwrap();
        let path = dir.join(file["file"].as_str().unwrap());
        let original = fs::read(&path).unwrap();
        let mut data = original.clone();
        data.extend(format!("{extra}\n").as_bytes());
        file["sha256"] = json!(format!("{:x}", Sha256::digest(&data)));
        fs::write(&path, data).unwrap();
        write(&changed);
        let error = build(&dir).err().unwrap().to_string();
        if name == "mt_parcel" {
            changed["omit_conflicting_parcel_ids"] = json!(true);
            write(&changed);
            let result = build(&dir).unwrap();
            assert_eq!(result.audit["stats"]["omitted_parcel_ids"], 1);
            assert_eq!(result.audit["stats"]["omitted_parcel_rows"], 2);
        }
        if name == "mt_town" && extra.starts_with("141011") {
            changed["prefer_residential"] = json!(true);
            write(&changed);
            assert_eq!(build(&dir).unwrap().audit["stats"]["dual_system_towns"], 1);
        }
        assert!(
            if extra.starts_with("141012") {
                error.contains("lg_code")
            } else {
                error.contains(name) && error.matches("line").count() == 2
            },
            "{error}"
        );
        fs::write(path, original).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn polygon_rejects_offshore_and_foreign_isj() {
    let dir = std::env::temp_dir().join(format!("jgeocode-geo-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for e in fs::read_dir("../../eval/fixtures/abr_isj_sample").unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    let g = json!({"type":"FeatureCollection","features":[
    {"type":"Feature","properties":{"N03_007":"14101"},"geometry":{"type":"Polygon","coordinates":[[[138.999,34.999],[139.0015,34.999],[139.0015,35.0015],[138.999,35.0015],[138.999,34.999]]]}},
    {"type":"Feature","properties":{"N03_007":"14104"},"geometry":{"type":"Polygon","coordinates":[[[139.0015,35.0015],[139.0025,35.0015],[139.0025,35.0025],[139.0015,35.0025],[139.0015,35.0015]]]}}
    ]});
    fs::write(dir.join("boundary.geojson"), g.to_string()).unwrap();
    let b = build(&dir).unwrap();
    assert_eq!(b.audit["stats"]["polygon_checked"], true);
    for lat in ["35.002", "35.003"] {
        assert!(b.quarantine.iter().any(|v| v["lat"] == lat
            && v["reason"] == "polygon"
            && v["kind"].as_str().unwrap().starts_with("isj_")))
    }
    fs::remove_dir_all(dir).unwrap()
}
