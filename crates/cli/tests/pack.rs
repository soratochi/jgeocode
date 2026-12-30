use jgeocode_format::{inspect, seal};
use sha2::{Digest, Sha256};
use std::{fs, process::Command};

#[test]
fn package_roundtrip_and_rejection() {
    let dir = std::env::temp_dir().join(format!("jgeocode-pack-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
        if !ok {
            assert_eq!(String::from_utf8_lossy(&out.stderr).lines().count(), 1);
        }
        String::from_utf8(out.stdout).unwrap()
    };
    // Preserve nonzero alignment bytes and trailing bytes too.
    let mut bytes = jgeocode_builder::build("../../eval/fixtures/reverse_dict")
        .unwrap()
        .bytes;
    let (h, dirents) = inspect(&bytes, true).unwrap();
    let first = dirents[0].offset as usize;
    let gap = dirents
        .windows(2)
        .find_map(|w| {
            let end = w[0].offset + w[0].raw_len;
            (end < w[1].offset).then_some(end as usize)
        })
        .unwrap();
    bytes[gap] = 0x72;
    bytes.extend_from_slice(b"reserved");
    seal(&mut bytes, h).unwrap();
    fs::write(dir.join("in.jagc"), &bytes).unwrap();
    assert!(run(&["pack", "in.jagc", "--help"], true).contains("unpack"));
    let text = run(
        &[
            "pack",
            "in.jagc",
            "one.jagcp",
            "--threads=1",
            "--level",
            "3",
            "--json",
        ],
        true,
    );
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["sha256"], format!("{:x}", Sha256::digest(&bytes)));
    run(
        &[
            "pack",
            "--threads",
            "3",
            "--level=3",
            "in.jagc",
            "two.jagcp",
        ],
        true,
    );
    let packed = fs::read(dir.join("one.jagcp")).unwrap();
    assert_eq!(packed, fs::read(dir.join("two.jagcp")).unwrap());
    run(
        &[
            "unpack",
            "one.jagcp",
            "back.jagc",
            "--threads",
            "2",
            "--verify",
            "--json",
        ],
        true,
    );
    assert_eq!(fs::read(dir.join("back.jagc")).unwrap(), bytes);
    for args in [
        ["pack", "in.jagc", "bad.jagcp", "--threads=0"],
        ["pack", "in.jagc", "bad.jagcp", "--level=7"],
        ["pack", "in.jagc", "bad.jagcp", "--verify"],
        ["unpack", "one.jagcp", "bad.jagc", "--level=9"],
    ] {
        run(&args, false);
    }
    let reject = |bad: &[u8]| {
        fs::write(dir.join("bad.jagcp"), bad).unwrap();
        run(&["unpack", "bad.jagcp", "bad.jagc"], false);
        assert!(!dir.join("bad.jagc").exists());
        assert!(
            !fs::read_dir(&dir).unwrap().any(|e| e
                .unwrap()
                .path()
                .extension()
                .is_some_and(|s| s == "part"))
        );
    };
    for pos in [
        0,
        4,
        60,
        64 + first + 3,
        64 + first + 16,
        64 + first + 32,
        64 + first + 40,
        packed.len() - 1,
    ] {
        let mut bad = packed.clone();
        bad[pos] ^= 1;
        reject(&bad)
    }
    let mut bad = packed.clone();
    bad[16] ^= 1;
    let crc = crc32fast::hash(&bad[..60]);
    bad[60..64].copy_from_slice(&crc.to_le_bytes());
    reject(&bad);
    let mut bomb = packed.clone();
    let at = 64 + first + 32;
    bomb[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    reject(&bomb);
    reject(&packed[..packed.len() - 1]);
    let mut extra = packed.clone();
    extra.push(1);
    reject(&extra);
    run(&["unpack", "bad.jagcp", "back.jagc"], false);
    assert_eq!(fs::read(dir.join("back.jagc")).unwrap(), bytes);
    let source = fs::canonicalize("../../eval/fixtures/reverse_dict").unwrap();
    run(
        &[
            "build",
            "--profile",
            "compact",
            source.to_str().unwrap(),
            "c.jagc",
        ],
        true,
    );
    let raw = fs::read(dir.join("c.jagc")).unwrap();
    let (header, entries) = inspect(&raw, true).unwrap();
    assert_eq!(header.format_major, 2);
    let fc = entries
        .iter()
        .find(|e| e.section_id == jgeocode_format::SectionKind::TrieTownFC as u16)
        .unwrap()
        .offset as usize;
    let mut broken = raw.clone();
    broken[fc + 8..fc + 12].copy_from_slice(&u32::MAX.to_le_bytes());
    seal(&mut broken, header).unwrap();
    assert!(jgeocode_core::Dict::open(&broken).is_err());
    assert!(jgeocode_core::Dict::open_verified(&broken).is_err());
    // Keep the same input directory and vary only the build worker count.
    for workers in ["1", "3"] {
        let output = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .current_dir(&dir)
            .env("RAYON_NUM_THREADS", workers)
            .args([
                "build",
                "--profile=compact",
                source.to_str().unwrap(),
                &format!("t{workers}.jagc"),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(raw, fs::read(dir.join(format!("t{workers}.jagc"))).unwrap());
    }
    assert!(run(&["verify", "c.jagc"], true).contains("boundary_tolerance_m=10"));
    let attr: serde_json::Value =
        serde_json::from_str(&run(&["attribution", "c.jagc"], true)).unwrap();
    assert_eq!(attr["profile"], "compact");
    assert_eq!(attr["coastline_margin_m"], 0);
    let default = run(&["pack", "c.jagc", "default.jagcp", "--json"], true);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&default).unwrap()["level"],
        19
    );
    run(&["pack", "c.jagc", "no.jagcp", "--level", "11"], false);
    for (file, threads) in [("a.jagcp", "1"), ("b.jagcp", "4")] {
        run(
            &["pack", "c.jagc", file, "--level", "3", "--threads", threads],
            true,
        );
    }
    let v2 = fs::read(dir.join("a.jagcp")).unwrap();
    assert_eq!(v2, fs::read(dir.join("b.jagcp")).unwrap());
    assert_eq!(&v2[..6], b"JGPK\x02\0");
    run(&["unpack", "a.jagcp", "c2.jagc", "--verify"], true);
    assert_eq!(fs::read(dir.join("c2.jagc")).unwrap(), raw);
    let n = jgeocode_format::compact::word(&v2, 12).unwrap();
    for pos in [8, 16, 64 + 20 * (n - 1) + 4, 64 + 8, 64 + 12, v2.len() - 1] {
        let mut corrupt = v2.clone();
        if pos == 8 || pos == 72 {
            corrupt[pos..pos + 4].copy_from_slice(&u32::MAX.to_le_bytes())
        } else {
            corrupt[pos] ^= 255
        }
        let mut crc = crc32fast::Hasher::new();
        crc.update(&corrupt[..60]);
        crc.update(&corrupt[64..64 + n * 20]);
        corrupt[60..64].copy_from_slice(&crc.finalize().to_le_bytes());
        reject(&corrupt)
    }
    fs::remove_dir_all(dir).unwrap();
}
