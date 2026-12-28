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
