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
    for literal in ["--help", "-h", "--version", "-V", "help"] {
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
