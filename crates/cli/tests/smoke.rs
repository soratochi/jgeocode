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
