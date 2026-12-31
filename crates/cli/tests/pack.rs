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

struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new(case: &str) -> Self {
        let p = std::env::temp_dir().join(format!("jg-{case}-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn run(&self, args: &[&str], ok: bool) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_jgeocode"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.success(), ok, "{args:?} {err}");
        err
    }
    fn roundtrip(&self, raw: &[u8]) {
        jgeocode_core::Dict::open_verified(raw).unwrap();
        fs::write(self.0.join("in.jagc"), raw).unwrap();
        self.run(&["pack", "in.jagc", "out.jagcp"], true);
        assert_eq!(
            &fs::read(self.0.join("out.jagcp")).unwrap()[..6],
            b"JGPK\x02\0"
        );
        self.run(&["unpack", "out.jagcp", "back.jagc", "--verify"], true);
        let back = fs::read(self.0.join("back.jagc")).unwrap();
        assert_eq!(Sha256::digest(raw), Sha256::digest(&back));
        assert!(raw == back);
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn compact_bytes(path: &std::path::Path) -> Vec<u8> {
    let mut cur = std::io::Cursor::new(Vec::new());
    jgeocode_builder::build_compact(path, &mut cur, &mut std::io::sink()).unwrap();
    cur.into_inner()
}
const FIXTURE: &str = "../../eval/fixtures/reverse_dict";
#[test]
fn compact_degenerate_ring_near_odd_cell_edge() {
    use jgeocode_format::{SectionKind, boundary, column};
    let d = Scratch::new("degenerate");
    fs::copy(format!("{FIXTURE}/source.json"), d.0.join("source.json")).unwrap();
    let header = include_str!("../../../eval/fixtures/reverse_dict/abr.csv")
        .lines()
        .next()
        .unwrap();
    fs::write(
        d.0.join("abr.csv"),
        format!("{header}\n131041,東京都,,新宿区,,1,小島,,,,true,1,0,,,,,,,,\n"),
    )
    .unwrap();
    let ring = |y: i32, pts: &[(i32, i32)]| {
        vec![
            pts.iter()
                .chain(pts.first())
                .map(|&(x, v)| [122. + f64::from(x) / 1e7, 20. + f64::from(y + v) / 1e7])
                .collect::<Vec<_>>(),
        ]
    };
    let polygons = [
        ring(
            31250,
            &[
                (145, 10),
                (250, 15),
                (155, 45),
                (146, 14),
                (10, 14),
                (10, 12),
                (145, 12),
            ],
        ),
        ring(0, &[(60, 500), (80, 600), (60, 700)]),
    ];
    fs::write(d.0.join("boundary.geojson"),serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"lg_code":131041},"geometry":{"type":"MultiPolygon","coordinates":polygons}}]}).to_string()).unwrap();
    let raw = compact_bytes(&d.0);
    let dict = jgeocode_core::Dict::open_verified(&raw).unwrap();
    let b = dict.section(SectionKind::BoundaryGeom).unwrap();
    let offsets = column::<u32>(b, 0).unwrap();
    let data = column::<u8>(b, 1).unwrap();
    assert_eq!(offsets.len(), 3);
    for i in 0..2 {
        let row = boundary::cell(offsets, data, i).unwrap();
        assert_eq!(row[0] & 1, 1, "cell {i}");
    }
    d.roundtrip(&raw);
}
#[test]
fn jgpk_v2_unaligned_and_non_multiple_of_8_buffer() {
    let d = Scratch::new("unaligned");
    let mut b = compact_bytes(FIXTURE.as_ref());
    let h = inspect(&b, true).unwrap().0;
    b.resize(b.len().next_multiple_of(8) + 3, 0xad);
    seal(&mut b, h).unwrap();
    let mut storage = vec![0u64; b.len().div_ceil(8) + 1];
    let shifted = &mut bytemuck::cast_slice_mut::<_, u8>(&mut storage)[1..=b.len()];
    shifted.copy_from_slice(&b);
    assert_ne!(shifted.as_ptr().align_offset(8), 0);
    jgeocode_core::Dict::open_verified(shifted).unwrap();
    fs::write(d.0.join("odd.jagc"), shifted).unwrap();
    d.run(&["pack", "odd.jagc", "odd.jagcp"], true);
    d.run(&["unpack", "odd.jagcp", "back.jagc", "--verify"], true);
    let back = fs::read(d.0.join("back.jagc")).unwrap();
    assert_eq!(Sha256::digest(&b), Sha256::digest(&back));
    assert_eq!(back.len() % 8, 3);
}
#[test]
fn reject_unknown_profile_flags_and_unexpected_v2_sections() {
    use jgeocode_core::{Dict, HeaderError};
    let d = Scratch::new("unknown");
    let reject = |b: &[u8]| {
        assert!(matches!(Dict::open(b), Err(HeaderError::Unsupported)));
        assert!(matches!(
            Dict::open_verified(b),
            Err(HeaderError::Unsupported)
        ));
        fs::write(d.0.join("bad.jagc"), b).unwrap();
        d.run(&["verify", "bad.jagc"], false);
        d.run(&["pack", "bad.jagc", "out.jagcp"], false);
        assert!(!d.0.join("out.jagcp").exists());
    };
    let mut v1 = jgeocode_builder::build(FIXTURE).unwrap().bytes;
    let h = inspect(&v1, true).unwrap().0;
    for flag in [8, 1 << 31] {
        seal(
            &mut v1,
            jgeocode_format::FileHeader {
                profile_flags: h.profile_flags | flag,
                ..h
            },
        )
        .unwrap();
        reject(&v1);
    }
    let v2 = compact_bytes(FIXTURE.as_ref());
    let (h, dir) = inspect(&v2, true).unwrap();
    let end = 64 + dir.len() * 32;
    assert!(end + 32 <= dir[0].offset as usize);
    for (id, codec) in [(16u16, 0), (500, 0), (500, 1)] {
        let mut b = v2.clone();
        b[end..end + 32].fill(0);
        b[end..end + 2].copy_from_slice(&id.to_le_bytes());
        b[end + 2] = codec;
        let offset = b.len().next_multiple_of(64);
        b.resize(offset, 0);
        b[end + 8..end + 16].copy_from_slice(&(offset as u64).to_le_bytes());
        seal(
            &mut b,
            jgeocode_format::FileHeader {
                section_count: h.section_count + 1,
                ..h
            },
        )
        .unwrap();
        reject(&b);
    }
    let mut b = v2.clone();
    b[66] = 1;
    seal(&mut b, h).unwrap();
    reject(&b);
}
#[test]
fn jgpk_v1_rejects_oversize_before_staging() {
    let d = Scratch::new("oversize");
    let mut h = [0u8; 64];
    h[..6].copy_from_slice(b"JGPK\x01\0");
    h[8..16].copy_from_slice(&((16u64 << 30) + 1).to_le_bytes());
    let crc = crc32fast::hash(&h[..60]);
    h[60..].copy_from_slice(&crc.to_le_bytes());
    fs::write(d.0.join("big.jagcp"), h).unwrap();
    assert!(
        d.run(&["unpack", "big.jagcp", "out.jagc"], false)
            .contains("16 GiB")
    );
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1);
}

#[test]
fn hokkaido_single_kanji_town_with_leading_zero_number() {
    use jgeocode_core::{Dict, GeocodeStatus};
    let d = Scratch::new("hokkaido");
    fs::copy(format!("{FIXTURE}/source.json"), d.0.join("source.json")).unwrap();
    let header = include_str!("../../../eval/fixtures/reverse_dict/abr.csv")
        .lines()
        .next()
        .unwrap();
    let mut rows = format!("{header}\n");
    for (i, town) in ["字東,,", "東一丁目,東,1", "北1条西2丁目,北1条西,2"]
        .iter()
        .enumerate()
    {
        rows += &format!(
            "011011,北海道,,〇〇市,,{},{town},,false,1,0,,,430000000,1410000000,,,,\n",
            i + 1
        );
    }
    fs::write(d.0.join("abr.csv"), rows).unwrap();
    fs::write(d.0.join("boundary.geojson"),serde_json::json!({"type":"FeatureCollection","features":[{"type":"Feature","properties":{"lg_code":11011},"geometry":{"type":"Polygon","coordinates":[[[140.99,42.99],[141.01,42.99],[141.01,43.01],[140.99,43.01],[140.99,42.99]]]}}]}).to_string()).unwrap();
    let lite = jgeocode_builder::build_profile(&d.0, true, None)
        .unwrap()
        .bytes;
    let compact = compact_bytes(&d.0);
    let da = Dict::open_verified(&lite).unwrap();
    let fc = Dict::open_verified(&compact).unwrap();
    for (tail, name, residual) in [
        ("東01-2", "字東", "01-2"),
        ("東007号室", "字東", "007号室"),
        ("東01丁目", "東一丁目", ""),
        ("北01条西2丁目", "北1条西2丁目", ""),
    ] {
        let q = format!("北海道〇〇市{tail}");
        let result = da.geocode(&q);
        assert_eq!(format!("{result:?}"), format!("{:?}", fc.geocode(&q)));
        let GeocodeStatus::Resolved(a) = result.status else {
            panic!("{q}: {result:?}")
        };
        assert_eq!(da.town_name(a.town_idx.unwrap()), Some(name));
        assert_eq!(a.matched_raw, q.strip_suffix(residual).unwrap());
        assert_eq!(a.residual, residual);
    }
}
