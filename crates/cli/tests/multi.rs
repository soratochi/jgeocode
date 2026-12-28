use std::{fs, process::Command};
#[test]
fn audit_and_bench() {
    let dir = std::env::temp_dir().join(format!("jgeocode-bench-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let sample = fs::canonicalize("../../eval/fixtures/abr_isj_sample").unwrap();
    run(&["build", sample.to_str().unwrap(), "d.jagc"]);
    let log = fs::read_to_string(dir.join("quarantine_coords.jsonl")).unwrap();
    let mut reasons = Vec::new();
    for line in log.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(v["lg_code"], "141011");
        assert!(v["line"].as_u64().unwrap() > 1);
        for k in ["lat", "lon", "file", "kind"] {
            assert!(v[k].is_string())
        }
        reasons.push(v["reason"].as_str().unwrap().to_owned());
    }
    reasons.sort();
    assert_eq!(reasons, ["bbox", "swapped", "town_distance"]);
    assert!(run(&["bench", "--help"]).contains("addresses.txt"));
    fs::write(dir.join("in.txt"), "例示市中央区山町4-11\n例示市中央区双町").unwrap();
    for args in [
        vec!["bench", "--json", "d.jagc", "in.txt"],
        vec!["bench", "d.jagc"],
    ] {
        let v: serde_json::Value = serde_json::from_str(&run(&args)).unwrap();
        assert_eq!(v["input_count"], if args.len() == 2 { 4 } else { 2 });
        for k in ["sorted", "unsorted"] {
            let m = &v[k];
            assert!(m["queries_per_second"].as_f64().unwrap() > 0.);
            let q = |key: &str| m[key].as_u64().unwrap();
            assert!(q("p50_ns") <= q("p95_ns") && q("p95_ns") <= q("p99_ns"))
        }
    }
    fs::remove_dir_all(dir).unwrap()
}
