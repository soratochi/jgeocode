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
fn help() {
    for cmd in ["", "forward", "build", "verify", "attribution", "reverse"] {
        for flag in ["--help", "help", "-h", "--version", "-V"] {
            let mut args = vec![];
            if !cmd.is_empty() {
                args.push(cmd)
            }
            args.push(flag);
            cli(&args, true);
        }
        cli(&[cmd], false);
    }
    cli(&["unknown"], false);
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
    cli(
        &["forward", path, "東京都新宿区西新宿2-8-1", "--verify"],
        true,
    );
    cli(&["attribution", "--verify", path], true);
    let r: serde_json::Value =
        serde_json::from_str(&cli(&["forward", "--json", path, "中央区本町2"], true)).unwrap();
    assert_eq!(r["status"], "Ambiguous");
    assert_eq!(r["candidates"][0]["lg_code"], "271284");
    assert!(cli(&["reverse", path, "35", "139"], true).contains("Unsupported"));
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
