use std::{fs, process::Command};
#[test]
fn cli_smoke() {
    let dir = std::env::temp_dir().join(format!("jgeocode-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for f in ["source.json", "abr.csv"] {
        fs::copy(format!("../../eval/fixtures/mini_dict/{f}"), dir.join(f)).unwrap();
    }
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["build", ".", "fixture.jagc"]);
    assert!(run(&["verify", "fixture.jagc"]).contains("OK"));
    assert!(run(&["attribution", "fixture.jagc"]).contains("license"));
    let text = run(&["forward", "fixture.jagc", "東京都新宿区西新宿2-8-1"]);
    assert!(text.contains("131041") && text.contains("Rsdt"));
    assert!(run(&["forward", "fixture.jagc", "中央区本町1-1"]).contains("MultipleMunicipalities"));
    for f in ["source.json", "abr.csv", "fixture.jagc", "build_audit.json"] {
        fs::remove_file(dir.join(f)).unwrap()
    }
    fs::remove_dir(dir).unwrap()
}

#[test]
fn streaming_is_deterministic_and_cleans_up() {
    let dir = std::env::temp_dir().join(format!("jgeocode-stream-{}", std::process::id()));
    let scratch = dir.join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let out = dir.join("out.jagc");
    let run = |source: &str, n: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .env("TMPDIR", &scratch)
            .env("TEMP", &scratch)
            .env("TMP", &scratch)
            .env("RAYON_NUM_THREADS", n)
            .args(["build", source])
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
        assert!(
            !fs::read_dir(&dir).unwrap().any(|e| e
                .unwrap()
                .path()
                .extension()
                .is_some_and(|s| s == "part"))
        );
        output.status.success()
    };
    let source = "../../eval/fixtures/reverse_dict";
    assert!(run(source, "1"));
    let bytes = fs::read(&out).unwrap();
    assert_eq!(bytes, jgeocode_builder::build(source).unwrap().bytes);
    assert!(run(source, "3"));
    assert_eq!(bytes, fs::read(&out).unwrap());
    fs::write(dir.join("source.json"), "{}").unwrap();
    assert!(!run(dir.to_str().unwrap(), "1"));
    assert_eq!(bytes, fs::read(&out).unwrap());
    fs::remove_dir_all(dir).unwrap();
}
