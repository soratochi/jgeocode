use std::{fs, process::Command};
fn cli(args: &[&str], ok: bool) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(if ok { 0 } else { 1 }),
        "{args:?}: {o:?}"
    );
    let (msg, empty) = if ok {
        (o.stdout, o.stderr)
    } else {
        (o.stderr, o.stdout)
    };
    assert!(!msg.is_empty() && empty.is_empty());
    String::from_utf8(msg).unwrap()
}
#[test]
fn quarantine_follows_the_verified_dictionary() {
    use sha2::{Digest, Sha256};
    let dir = std::env::temp_dir().join(format!("jgeocode-owner-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let dict = dir.join("demo.jagc");
    let audit = dir.join("build_audit.json");
    let log = dir.join("quarantine_coords.jsonl");
    let single = "../../eval/fixtures/mini_dict";
    let split = "../../eval/fixtures/abr_isj_sample";
    let path = dict.to_str().unwrap();
    let read = || {
        let bytes = fs::read(&dict).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&fs::read(&audit).unwrap()).unwrap();
        let lines = fs::read(&log).unwrap();
        let owner = &record["quarantine_owner"];
        let sha = |data: &[u8]| format!("{:x}", Sha256::digest(data));
        assert_eq!(owner["filename_sha256"], sha(b"demo.jagc"));
        assert_eq!(owner["dictionary_sha256"], sha(&bytes));
        assert_eq!(owner["log_sha256"], sha(&lines));
        assert!(!lines.is_empty());
        record
    };
    cli(&["build", split, path], true);
    let first = read();
    // Simulate a prior split build with no quarantined coordinates.
    let mut previous = first.clone();
    previous["quarantine_owner"]["log_sha256"] = format!("{:x}", Sha256::digest([])).into();
    fs::write(&log, []).unwrap();
    fs::write(&audit, previous.to_string()).unwrap();
    cli(&["build", split, path], true);
    assert_eq!(first["quarantine_owner"], read()["quarantine_owner"]);
    cli(&["build", single, path], true);
    cli(&["verify", path], true);
    let record: serde_json::Value = serde_json::from_slice(&fs::read(audit).unwrap()).unwrap();
    assert!(record.get("quarantine_owner").is_none());
    assert!(!log.exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unverified_quarantine_blocks_both_input_modes_without_changes() {
    let dir = std::env::temp_dir().join(format!("jgeocode-mismatch-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let dict = dir.join("demo.jagc");
    let other = dir.join("other.jagc");
    let audit = dir.join("build_audit.json");
    let log = dir.join("quarantine_coords.jsonl");
    let split = "../../eval/fixtures/abr_isj_sample";
    cli(&["build", split, dict.to_str().unwrap()], true);
    // Even a byte-identical dictionary under a different name must not claim the log.
    fs::copy(&dict, &other).unwrap();
    let snapshot = || [&dict, &other, &audit, &log].map(|p| fs::read(p).ok());
    let reject = |out: &std::path::Path| {
        let before = snapshot();
        for src in [split, "../../eval/fixtures/mini_dict"] {
            let msg = cli(&["build", src, out.to_str().unwrap()], false);
            assert!(msg.contains("別の出力ディレクトリ"));
            assert_eq!(snapshot(), before);
            assert_eq!(
                fs::read_dir(&dir).unwrap().count(),
                before.iter().flatten().count()
            );
        }
    };
    reject(&other);
    for file in [&dict, &log, &audit] {
        let original = fs::read(file).unwrap();
        fs::remove_file(file).unwrap();
        reject(&dict);
        fs::write(file, "changed").unwrap();
        reject(&dict);
        fs::write(file, original).unwrap();
    }
    let mut legacy: serde_json::Value = serde_json::from_slice(&fs::read(&audit).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("quarantine_owner");
    fs::write(&audit, legacy.to_string()).unwrap();
    reject(&dict);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn build_publishes_dictionary_only_with_audit() {
    let dir = std::env::temp_dir().join(format!("jgeocode-publish-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let out = dir.join("demo.jagc");
    let audit = dir.join("build_audit.json");
    let path = out.to_str().unwrap();
    let build = |ok| {
        cli(
            &[
                "build",
                "--profile",
                "compact",
                "../../eval/fixtures/reverse_dict",
                path,
            ],
            ok,
        );
    };
    fs::create_dir(&audit).unwrap();
    build(false);
    assert!(!out.exists());
    assert!(audit.is_dir());
    fs::remove_dir(&audit).unwrap();

    // An invalid dictionary destination must not leave a new audit behind.
    fs::create_dir(&out).unwrap();
    build(false);
    assert!(!audit.exists());
    fs::remove_dir(&out).unwrap();
    build(true);
    let bytes = fs::read(&out).unwrap();
    let record = fs::read(&audit).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(json["smoke"]["verified"], true);
    assert_eq!(json["total_bytes"], bytes.len());
    let count = fs::read_dir(&dir).unwrap().count();

    let backup = dir.join(".jgeocode-build-backup");
    fs::create_dir(&backup).unwrap();
    cli(&["build", "../../eval/fixtures/mini_dict", path], false);
    assert_eq!(fs::read(&out).unwrap(), bytes);
    assert_eq!(fs::read(&audit).unwrap(), record);
    fs::remove_dir(backup).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), count);

    cli(&["build", "../../eval/fixtures/mini_dict", path], true);
    cli(&["verify", path], true);
    assert_ne!(fs::read(&out).unwrap(), bytes);
    assert_ne!(fs::read(&audit).unwrap(), record);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn help() {
    for cmd in [
        "",
        "forward",
        "build",
        "verify",
        "attribution",
        "reverse",
        "bench",
        "pack",
        "unpack",
    ] {
        for flag in ["--help", "help", "-h", "--version", "-V"] {
            let mut args = vec![];
            if !cmd.is_empty() {
                args.push(cmd)
            }
            args.push(flag);
            let output = cli(&args, true);
            if matches!(flag, "--version" | "-V") {
                assert_eq!(
                    output.trim(),
                    concat!("jgeocode ", env!("CARGO_PKG_VERSION"))
                );
            } else {
                assert!(output.contains("forward [--verify]"));
            }
        }
        cli(&[cmd], false);
    }
    cli(&["unknown"], false);
    for flag in ["--version", "-V", "--help", "-h"] {
        assert!(cli(&["bogus", flag], false).contains("unknown command bogus"));
    }
    assert!(cli(&["forward", "--help", "--", "-V"], true).contains("forward [--verify]"));
}
#[test]
fn polygon_and_multipolygon_validate_rings_and_holes() {
    use serde_json::{Value, json};
    let dir = std::env::temp_dir().join(format!("jgeocode-rings-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let base = std::path::Path::new("../../eval/fixtures/reverse_dict");
    for name in ["source.json", "abr.csv"] {
        fs::copy(base.join(name), dir.join(name)).unwrap();
    }
    let mut data: Value =
        serde_json::from_slice(&fs::read(base.join("boundary.geojson")).unwrap()).unwrap();
    let multi = data["features"][0]["geometry"].clone();
    let polygon = json!({"type":"Polygon", "coordinates":multi["coordinates"][0]});
    let out = dir.join("test.jagc");
    let mut check = |geometry: &Value, error: Option<&str>| {
        data["features"][0]["geometry"] = geometry.clone();
        fs::write(dir.join("boundary.geojson"), data.to_string()).unwrap();
        for profile in ["compact", "lite"] {
            let path = out.to_str().unwrap();
            let msg = cli(
                &["build", "--profile", profile, dir.to_str().unwrap(), path],
                error.is_none(),
            );
            if let Some(reason) = error {
                assert!(msg.contains(reason), "{profile}: {msg}");
                assert!(!out.exists());
            } else {
                cli(&["verify", path], true);
                for (lat, lon, status) in [
                    ("35.702", "139.702", "SeaOrOutside"),
                    ("35.6895", "139.6917", "Resolved"),
                ] {
                    let result = cli(
                        &["reverse", "--no-coastal-margin", "--json", path, lat, lon],
                        true,
                    );
                    assert_eq!(
                        serde_json::from_str::<Value>(&result).unwrap()["status"],
                        status
                    );
                }
                fs::remove_file(&out).unwrap();
            }
        }
    };
    for shape in [&polygon, &multi] {
        check(shape, None);
        for (ring, error) in [
            (
                json!([[139, 35, "a"], [139.1, 35], [139.2, 35.1], [139, 35, "b"]]),
                "invalid extra coordinate",
            ),
            (
                json!([[139, 35], [139.1, 35], [139.2, 35], [139, 35]]),
                "zero-area exterior ring",
            ),
            (
                json!([[139, 35], [139, 35.1], [139, 35.2], [139, 35]]),
                "zero-area exterior ring",
            ),
            (
                json!([[139, 35], [139.001, 35.002], [139.003, 35.006], [139, 35]]),
                "zero-area exterior ring",
            ),
        ] {
            let mut bad = shape.clone();
            if bad["type"] == "MultiPolygon" {
                bad["coordinates"][1][0] = ring;
            } else {
                bad["coordinates"][0] = ring;
            }
            check(&bad, Some(error));
        }
        for (hole, error) in [
            (
                json!([
                    [139.79, 35.79],
                    [139.79, 35.81],
                    [139.81, 35.81],
                    [139.81, 35.79],
                    [139.79, 35.79]
                ]),
                "hole outside exterior ring",
            ),
            (
                json!([
                    [139.69, 35.69],
                    [139.75, 35.69],
                    [139.69, 35.70],
                    [139.69, 35.69]
                ]),
                "hole outside exterior ring",
            ),
            (
                polygon["coordinates"][0].clone(),
                "hole shares exterior edge",
            ),
        ] {
            let mut bad = shape.clone();
            if bad["type"] == "MultiPolygon" {
                bad["coordinates"][0][1] = hole;
            } else {
                bad["coordinates"][1] = hole;
            }
            check(&bad, Some(error));
        }
        for index in [0, 1] {
            let mut open = shape.clone();
            let rings = if open["type"] == "MultiPolygon" {
                &mut open["coordinates"][0]
            } else {
                &mut open["coordinates"]
            };
            rings[index].as_array_mut().unwrap().pop();
            check(&open, Some("unclosed ring"));
        }
    }
    let mut later = multi.clone();
    later["coordinates"][1][0].as_array_mut().unwrap().pop();
    check(&later, Some("unclosed ring"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn policies() {
    let dir = std::env::temp_dir().join(format!("jgeocode-opts-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("mini.jagc");
    let path = file.to_str().unwrap();
    let source = dir.to_str().unwrap();
    let base = std::path::Path::new("../../eval/fixtures/mini_dict");
    fs::copy(base.join("abr.csv"), dir.join("abr.csv")).unwrap();
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(fs::read(base.join("source.json")).unwrap());
    fs::write(dir.join("source.json"), bytes).unwrap();
    cli(&["build", source, path], true);
    for arg in ["--=", "--=ignored"] {
        assert!(cli(&["verify", arg, path], false).contains(&format!("unknown option {arg}")));
    }
    let packed = dir.join("mini.jagcp");
    cli(
        &["pack", "--level=19", path, packed.to_str().unwrap()],
        true,
    );
    fs::remove_file(packed).unwrap();
    for literal in [
        "--help",
        "-h",
        "--version",
        "-V",
        "help",
        "--=",
        "--=ignored",
    ] {
        let output = cli(&["forward", "--json", path, "--", literal], true);
        let result: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(result["status"], "Unresolved");
        assert_eq!(result["input_byte_len"], literal.len());
    }
    cli(
        &["forward", path, "東京都新宿区西新宿2-8-1", "--verify"],
        true,
    );
    cli(&["attribution", "--verify", path], true);
    let r: serde_json::Value =
        serde_json::from_str(&cli(&["forward", "--json", path, "中央区本町2"], true)).unwrap();
    assert_eq!(r["status"], "Ambiguous");
    assert_eq!(r["candidates"][0]["lg_code"], "271284");
    let unavailable = if cfg!(feature = "reverse") {
        "Unsupported"
    } else {
        "FeatureDisabled"
    };
    assert!(cli(&["reverse", path, "35", "139"], true).contains(unavailable));
    assert!(cli(&["bench", "--mode=reverse", path], false).contains(unavailable));
    let mut b = fs::read(path).unwrap();
    *b.last_mut().unwrap() ^= 1;
    fs::write(path, b).unwrap();
    cli(&["forward", path, "新宿区"], true);
    cli(&["attribution", path], true);
    for args in [
        vec!["verify", path],
        vec!["forward", "--verify", path, "新宿区"],
        vec!["attribution", "--verify", path],
    ] {
        assert!(cli(&args, false).contains("ContentHashMismatch"))
    }
    cli(&["verify", source], false);
    for name in ["abr.csv", "source.json", "build_audit.json", "mini.jagc"] {
        fs::remove_file(dir.join(name)).unwrap()
    }
    fs::remove_dir(dir).unwrap();
    cli(&["verify", path], false);
}

#[test]
fn option_diagnostics() {
    cli(&["reverse", "missing", "35", "139", "--help"], true);
    for args in [
        vec!["bench", "--mode", "bogus"],
        vec!["bench", "--iterations", "0"],
        vec!["forward", "--oops"],
        vec![
            "build",
            "../../eval/fixtures/reverse_dict",
            "missing-parent/out.jagc",
        ],
    ] {
        let msg = cli(&args, false);
        assert!(msg.starts_with("jgeocode: ") && msg.lines().count() == 1);
        assert!(msg.contains(if args[0] == "build" {
            "missing-parent"
        } else {
            args[1]
        }));
    }
}
#[cfg(feature = "reverse")]
#[test]
fn coordinates_and_bench() {
    let dir = std::env::temp_dir().join(format!("cli-rev-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let f = dir.join("test.jagc");
    let path = f.to_str().unwrap();
    cli(&["build", "../../eval/fixtures/reverse_dict", path], true);
    let parse =
        |args: &[&str]| serde_json::from_str::<serde_json::Value>(&cli(args, true)).unwrap();
    let xy = serde_json::json!({"lat_e7":356895000,"lon_e7":1396917000});
    assert_eq!(
        parse(&["forward", path, "東京都新宿区試験町1-1", "--json"])["coord"],
        xy
    );
    assert_eq!(
        parse(&[
            "reverse",
            path,
            "35.6895",
            "139.6917",
            "--max-distance-m=500",
            "--json"
        ])["matched_coord"],
        xy
    );
    for lat in ["NaN", "inf"] {
        assert_eq!(
            parse(&["reverse", path, lat, "139", "--json"])["status"],
            "InvalidInput"
        );
    }
    cli(&["reverse", path, "bad", "139"], false);
    for mode in ["forward", "reverse"] {
        let b = parse(&["bench", path, "--mode", mode, "--json"]);
        assert_eq!(
            b["status_counts"]
                .as_object()
                .unwrap()
                .values()
                .map(|n| n.as_u64().unwrap())
                .sum::<u64>(),
            b["input_count"].as_u64().unwrap()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
