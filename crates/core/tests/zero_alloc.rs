mod common;
use common::*;
use jgeocode_core::{AmbiguityReason, MatchLevel, WarningFlags as W};
use jgeocode_core::{Dict, GeocodeStatus};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
struct Counter;
static COUNT: AtomicUsize = AtomicUsize::new(0);
fn bump() {
    COUNT.fetch_add(1, Relaxed);
}
#[global_allocator]
static GLOBAL: Counter = Counter;
// SAFETY: all requests are forwarded unchanged to System, with no allocating instrumentation.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        bump();
        // SAFETY: forwards the caller's valid layout.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: the same System allocator created p using l.
        unsafe { System.dealloc(p, l) }
    }
}
#[test]
fn zero_alloc() {
    COUNT.store(0, Relaxed);
    let control = std::hint::black_box(Box::new(123u64));
    assert!(COUNT.load(Relaxed) > 0);
    drop(control);
    check_duplicate_municipalities();
    check_branched_blocks();
    for n in [32, 33] {
        let mut body = String::new();
        for (i, code) in (130000..140000)
            .filter(|&v| jgeocode_format::validate_lg_code(v))
            .take(n)
            .enumerate()
        {
            body += &row(code, "試験市", 1, if i == 0 { "本町" } else { "東町" })
        }
        let bytes = fixture(&body).unwrap().bytes;
        let d = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let result = d.geocode("試験市本町1");
        let allocations = COUNT.load(Relaxed);
        assert_eq!(allocations, 0);
        if n == 32 {
            assert!(
                matches!(result.status,GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Block)
            );
        } else {
            assert!(
                matches!(result.status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count==33&&a.reason==AmbiguityReason::MultipleMunicipalities&&a.candidates.len()==16)
            )
        }
    }
    for n in [3, 64, 65, 128, 129] {
        let mut body = String::new();
        for id in 1..=n {
            body += &row(131041, "新宿区", id, "本町")
        }
        body += &row(131041, "新宿区", n + 1, "本町東");
        let bytes = fixture(&body).unwrap().bytes;
        let d = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let r = d.geocode("新宿区本町東1");
        assert_eq!(COUNT.load(Relaxed), 0);
        assert!(
            matches!(r.status,GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Block&&a.machiaza_id.unwrap().0==n+1)
        );
        COUNT.store(0, Relaxed);
        let result = d.geocode("新宿区本町1");
        assert_eq!(COUNT.load(Relaxed), 0);
        assert!(
            matches!(result.status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count as u32==n&&a.reason==AmbiguityReason::MultipleTowns&&a.candidates.len()==(n as usize).min(16))
        );
        // Both the stem and the full spelling emit each town. Only the last
        // town has block 1, so it must outrank even the first 64 entries.
        let mut body = String::new();
        for id in 1..=n {
            let block = if id == n { 1 } else { 2 };
            body += &format!(
                "131041,東京都,,新宿区,,{id},本町一丁目,本町,1,,false,{block},0,,,350000000,1390000000,350001000,1390002000,,\n"
            );
        }
        let bytes = fixture(&body).unwrap().bytes;
        let d = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let result = d.geocode("新宿区本町1丁目1");
        assert_eq!(COUNT.load(Relaxed), 0);
        let GeocodeStatus::Ambiguous(a) = result.status else {
            panic!("expected multiple towns");
        };
        assert_eq!(a.reason, AmbiguityReason::MultipleTowns);
        assert_eq!(u32::from(a.total_candidate_count), n);
        assert_eq!(a.candidates.len(), (n as usize).min(16));
        let best = &a.candidates.first().unwrap().resolved;
        assert_eq!(best.match_level, MatchLevel::Block);
        assert_eq!(best.machiaza_id.unwrap().0, n);
    }
    let data = jgeocode_builder::build("../../eval/fixtures/mini_dict")
        .unwrap()
        .bytes;
    let d = Dict::open_verified(&data).unwrap();
    for (input, tail) in [
        ("八王子市三崎町5 101号室", "5 101号室"),
        ("八王子市三崎町4 101号室", "101号室"),
    ] {
        COUNT.store(0, Relaxed);
        let result = d.geocode(input);
        assert_eq!(COUNT.load(Relaxed), 0);
        assert!(matches!(result.status, GeocodeStatus::Resolved(a) if a.residual == tail));
    }
    let long = format!("新宿区西新宿2-8-1 {}", "配送メモ".repeat(4096));
    for addr in [
        "東京都新宿区西新宿2-8-1",
        "京都市中京区河原町通三条上る東入恵比須町424",
        "小笠原村106160-2048",
        "札幌市中央区北1西2-3-4",
        "東京都新宿区西新宿",
        &long,
    ] {
        assert!(matches!(d.geocode(addr).status, GeocodeStatus::Resolved(_)));
        let expected = if addr.ends_with("西新宿") {
            MatchLevel::Municipality
        } else if addr.contains("新宿") {
            MatchLevel::Rsdt
        } else {
            MatchLevel::Block
        };
        COUNT.store(0, Relaxed);
        for _ in 0..1000 {
            assert!(matches!(
                std::hint::black_box(d.geocode(addr)).status,
                GeocodeStatus::Resolved(a) if a.match_level==expected
            ))
        }
        assert_eq!(COUNT.load(Relaxed), 0)
    }

    // More than two buckets share a prefix. Compare the entire result,
    // including competing IDs, warning bits, offsets and ordering.
    let src = std::path::Path::new("../../eval/fixtures/reverse_dict");
    let dir = std::env::temp_dir().join(format!("jgeocode-fc-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    for file in ["source.json", "boundary.geojson"] {
        std::fs::copy(src.join(file), dir.join(file)).unwrap();
    }
    let mut csv = std::fs::read_to_string(src.join("abr.csv")).unwrap();
    csv = csv.trim_end().to_string();
    csv.push('\n');
    for i in 100..180 {
        let key = match i {
            100 => "本町".into(),
            101 | 102 => "本町東".into(),
            _ => format!("本町丘{i}"),
        };
        csv += &row(131041, "新宿区", i, &key);
    }
    std::fs::write(dir.join("abr.csv"), csv).unwrap();
    let da = jgeocode_builder::build_profile(&dir, true, None)
        .unwrap()
        .bytes;
    let mut fc = std::io::Cursor::new(Vec::new());
    jgeocode_builder::build_compact(&dir, &mut fc, &mut std::io::sink()).unwrap();
    check_scan_limit(&dir);
    check_town_routes(&dir);
    check_municipalities_and_unnamed_towns();
    std::fs::remove_dir_all(&dir).unwrap();
    let da = Dict::open_verified(&da).unwrap();
    let fc = Dict::open_verified(fc.get_ref()).unwrap();
    for s in [
        "新宿区本町1",
        "新宿区本町東1",
        "新宿区 本町東１",
        "新宿区本\u{fe0f}町東1",
        "新宿区本町\u{e0100}丘１７９-2",
        "新宿区本 町東1",
        "新宿区本町丘150番",
    ] {
        let expected = da.try_forward(s).unwrap();
        COUNT.store(0, Relaxed);
        let got = std::hint::black_box(fc.try_forward(s)).unwrap();
        assert_eq!(COUNT.load(Relaxed), 0);
        assert_eq!(format!("{got:?}"), format!("{expected:?}"));
    }
    assert!(
        matches!(fc.geocode("新宿区本町東1").status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count==2)
    );
    #[cfg(feature = "reverse")]
    {
        use jgeocode_core::{ReverseOptions, ReverseStatus::*};
        COUNT.store(0, Relaxed);
        assert!(matches!(
            d.try_reverse(35., 139., Default::default()).unwrap().status,
            Unsupported
        ));
        assert_eq!(COUNT.load(Relaxed), 0);
        for (lite, compact) in [(false, false), (true, false), (true, true)] {
            let bytes = if compact {
                let mut out = std::io::Cursor::new(Vec::new());
                jgeocode_builder::build_compact(
                    "../../eval/fixtures/reverse_dict".as_ref(),
                    &mut out,
                    &mut std::io::sink(),
                )
                .unwrap();
                out.into_inner()
            } else {
                jgeocode_builder::build_profile("../../eval/fixtures/reverse_dict", lite, None)
                    .unwrap()
                    .bytes
            };
            let dict = Dict::open_verified(&bytes).unwrap();
            if lite {
                assert!(
                    dict.section(jgeocode_format::SectionKind::TownLatIndex)
                        .is_ok()
                );
                COUNT.store(0, Relaxed);
                for _ in 0..1000 {
                    assert!(
                        matches!(std::hint::black_box(dict.geocode("東京都新宿区試験町１-1 甲ビル")).status,
                    GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Town && a.matched_raw=="東京都新宿区試験町" && a.residual=="１-1 甲ビル")
                    );
                }
                assert_eq!(COUNT.load(Relaxed), 0);
            }
            for (y, x, status) in [
                (35.6895, 139.6917, 0),
                (27.10002, 142.20002, 0),
                (35.61, 139.77, if compact { 1 } else { 0 }), // margin-only point
                (35.4, 139.85, 1),
                (33.94, 135.94, 2),
                (33.94, 135.94, 5),
                (35.702, 139.702, 1),
                (35.015, 140.015, 3),
                (f64::NAN, 139., 4),
            ] {
                let o = ReverseOptions {
                    allow_municipality_only: status != 2,
                    ..Default::default()
                };
                COUNT.store(0, Relaxed);
                for _ in 0..1000 {
                    let r = std::hint::black_box(dict.try_reverse(y, x, o)).unwrap();
                    if status == 5 {
                        assert!(
                            matches!(r.status,Resolved(ref a) if a.match_level==MatchLevel::Municipality)
                        );
                        assert!(
                            r.warnings.contains(
                                jgeocode_core::ReverseWarningFlags::NO_POINT_WITHIN_RADIUS
                            )
                        );
                        continue;
                    }
                    assert!(matches!(
                        (status, r.status),
                        (0, Resolved(_))
                            | (1, SeaOrOutside)
                            | (2, OutOfRadius { .. })
                            | (3, UndeterminedArea)
                            | (4, InvalidInput)
                    ));
                }
                assert_eq!(COUNT.load(Relaxed), 0)
            }
        }
    }
}

fn check_scan_limit(dir: &std::path::Path) {
    let header = include_str!("../../../eval/fixtures/mini_dict/abr.csv")
        .lines()
        .next()
        .unwrap();
    let mut csv = format!("{header}\n");
    for (id, name) in [(1, "試験"), (2, "試験町"), (3, "試験町東")] {
        csv += &row(131041, "新宿区", id, name).replace("false,1,0,,,", "true,1,0,1,0,");
    }
    std::fs::write(dir.join("abr.csv"), csv).unwrap();
    let standard = jgeocode_builder::build(dir).unwrap().bytes;
    let mut compact = std::io::Cursor::new(Vec::new());
    jgeocode_builder::build_compact(dir, &mut compact, &mut std::io::sink()).unwrap();
    for (bytes, full) in [(&standard, true), (compact.get_ref(), false)] {
        let dict = Dict::open_verified(bytes).unwrap();
        let check = |input: &str, level, matched: &str, residual: &str| {
            COUNT.store(0, Relaxed);
            let r = dict.geocode(input);
            assert_eq!(COUNT.load(Relaxed), 0);
            assert_eq!(r.warnings.contains(W::SCAN_TRUNCATED), input.len() > 512);
            let GeocodeStatus::Resolved(a) = r.status else {
                panic!("unexpected status")
            };
            assert_eq!(a.match_level, level);
            assert_eq!(a.matched_raw, matched);
            assert_eq!(a.residual, residual);
        };
        for len in [511, 512] {
            let input = format!("{}新宿区試験町", " ".repeat(len - 18));
            check(&input, MatchLevel::Town, &input, "");
        }
        for pad in [492, 493, 494] {
            let prefix = format!("{}新宿区", " ".repeat(pad));
            for tail in ["試験町東", "試験町東1-1"] {
                check(
                    &format!("{prefix}{tail}"),
                    MatchLevel::Municipality,
                    &prefix,
                    tail,
                );
            }
        }
        if full {
            // Cut before, within and after each character of the suffix.
            for suffix in ["号室", "号館", "丁目", "番館", "号棟", "番棟", "番街"] {
                for pad in 484..=491 {
                    let block = format!("{}新宿区試験町1", " ".repeat(pad));
                    let residual = format!("1{suffix}");
                    check(
                        &format!("{block}-{residual}"),
                        MatchLevel::Block,
                        &block,
                        &residual,
                    );
                }
            }
            // A complete 号 at the actual end still denotes a residence.
            let address = format!("{}新宿区試験町1-1号", " ".repeat(488));
            check(&address, MatchLevel::Rsdt, &address, "");
        }
        for building in [String::new(), "建物".repeat(100)] {
            let input = format!("新宿区試験町東1-1{building}");
            if full {
                check(&input, MatchLevel::Rsdt, "新宿区試験町東1-1", &building);
            } else {
                check(
                    &input,
                    MatchLevel::Town,
                    "新宿区試験町東",
                    &format!("1-1{building}"),
                );
            }
        }
    }
}

// Run under the same single allocation counter as the other hot-path checks.
fn check_town_routes(dir: &std::path::Path) {
    let header = include_str!("../../../eval/fixtures/mini_dict/abr.csv")
        .lines()
        .next()
        .unwrap();
    for n in [1, 21, 63, 64, 65, 129] {
        let mut csv = format!("{header}\n");
        let mut add = |id, name: &str, block| {
            csv += &format!(
                "131041,東京都,,新宿区,,{id},{name},false,{block},0,,,350000000,1390000000,350001000,1390002000,,\n"
            );
        };
        // A shorter alias stem emits ID 1 before the canonical spelling.
        add(1, "本町一丁目,旧本町,1,本町", 1);
        for id in 2..=n {
            add(id, "本町一丁目,本町,1,", 1);
            add(200 + id, "西町,,,", 1);
            add(400 + id, "大字南町,,,", 1);
        }
        add(201, "元町,,,西町", 1);
        add(401, "南町,,,", 2);
        std::fs::write(dir.join("abr.csv"), csv).unwrap();
        let standard = jgeocode_builder::build(dir).unwrap().bytes;
        let mut compact = std::io::Cursor::new(Vec::new());
        jgeocode_builder::build_compact(dir, &mut compact, &mut std::io::sink()).unwrap();
        for bytes in [&standard, compact.get_ref()] {
            let dict = Dict::open_verified(bytes).unwrap();
            let query = |input: &'static str| {
                COUNT.store(0, Relaxed);
                let result = dict.geocode(input);
                assert_eq!(COUNT.load(Relaxed), 0);
                result
            };
            let r = query("新宿区本町一丁目1");
            assert!(!r.warnings.contains(W::ALIAS_MATCHED));
            if n == 1 {
                assert!(matches!(r.status, GeocodeStatus::Resolved(_)));
                continue;
            }
            let GeocodeStatus::Ambiguous(a) = r.status else {
                panic!()
            };
            assert_eq!(a.total_candidate_count, n);
            assert_eq!(a.reason, AmbiguityReason::MultipleTowns);
            let best = a.candidates.first().unwrap();
            assert_eq!(best.resolved.machiaza_id.unwrap().0, 1);
            assert!(!best.warnings.contains(W::ALIAS_MATCHED));
            let GeocodeStatus::Ambiguous(alias) = query("新宿区西町1").status else {
                panic!()
            };
            assert_eq!(alias.reason, AmbiguityReason::AliasCollision);
            let direct = query("新宿区南町1");
            assert!(!direct.warnings.contains(W::OAZA_OMITTED));
            assert!(
                matches!(direct.status,GeocodeStatus::Ambiguous(a) if a.total_candidate_count==n)
            );
        }
    }
}

fn check_branched_blocks() {
    let entry = |branch, number| {
        row(131041, "新宿区", 1, "試験町")
            .replace("false,1,0,,,", &format!("true,1,{branch},{number},0,"))
    };
    let ordinary = entry(0, 2);
    let branched = entry(2, 3);
    let both = format!("{ordinary}{branched}");
    let other = format!("{}{branched}", entry(0, 9));
    for (rows, tail, sub, number, residual, conflict) in [
        (&branched, "1-2-3", Some(2), Some(3), "", false),
        (&branched, "1-2", Some(2), None, "", false),
        (
            &branched,
            "1-2-3-101号室",
            Some(2),
            Some(3),
            "101号室",
            false,
        ),
        (&branched, "1-2-3号室", Some(2), None, "3号室", false),
        (&ordinary, "1-2", None, Some(2), "", false),
        (&both, "1-2", None, Some(2), "", true),
        (&both, "1-2-3", None, Some(2), "3", true),
        (&both, "1番2号", None, Some(2), "", false),
        (&both, "1-2番3号", Some(2), Some(3), "", false),
        (&other, "1-2-3", Some(2), Some(3), "", false),
    ] {
        let bytes = fixture(rows).unwrap().bytes;
        let dict = Dict::open_verified(&bytes).unwrap();
        let input = format!("新宿区試験町{tail}");
        COUNT.store(0, Relaxed);
        let result = dict.geocode(&input);
        assert_eq!(COUNT.load(Relaxed), 0);
        let GeocodeStatus::Resolved(a) = result.status else {
            panic!("{tail}")
        };
        assert_eq!(a.block_num, Some(1), "{tail}");
        assert_eq!(a.block_sub, sub, "{tail}");
        assert_eq!(a.rsdt_num, number, "{tail}");
        assert_eq!(
            a.match_level,
            if number.is_some() {
                MatchLevel::Rsdt
            } else {
                MatchLevel::Block
            }
        );
        assert_eq!(a.residual, residual, "{tail}");
        assert_eq!(
            result.warnings.contains(W::BLOCK_INTERPRETATION_CONFLICT),
            conflict,
            "{tail}"
        );
        assert!(
            !result
                .warnings
                .intersects(W::BLOCK_NOT_FOUND | W::RSDT_NOT_FOUND)
        );
    }
}

fn check_duplicate_municipalities() {
    // Omitting the ward and matching the ward alone emit the same ID.
    for (id, town, query, level) in [
        (1, "本町", "試験区未知町", MatchLevel::Municipality),
        (1, "本町", "試験区", MatchLevel::Municipality),
        (1, "本町", "試験区試験区本町1", MatchLevel::Block),
        (0, "", "試験区1", MatchLevel::Block),
    ] {
        let body = row(131016, "試験区", id, town).replace("試験区,,", "試験区,試験区,");
        let bytes = fixture(&body).unwrap().bytes;
        let dict = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let result = dict.geocode(query);
        assert_eq!(COUNT.load(Relaxed), 0);
        assert!(
            matches!(result.status, GeocodeStatus::Resolved(a) if a.match_level == level),
            "{query}"
        );
    }
    for n in [2, 32, 33] {
        let mut body = String::new();
        for code in (130000..140000)
            .filter(|&v| jgeocode_format::validate_lg_code(v))
            .take(n)
        {
            body += &row(code, "試験区", 1, "本町").replace("試験区,,", "試験区,試験区,");
        }
        let bytes = fixture(&body).unwrap().bytes;
        let dict = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let result = dict.geocode("試験区");
        assert_eq!(COUNT.load(Relaxed), 0);
        let GeocodeStatus::Ambiguous(a) = result.status else {
            panic!("distinct municipalities must remain ambiguous");
        };
        assert_eq!(a.reason, AmbiguityReason::MultipleMunicipalities);
        assert_eq!(usize::from(a.total_candidate_count), n);
        assert_eq!(a.candidates.len(), n.min(16));
    }
}

fn check_municipalities_and_unnamed_towns() {
    for n in [63, 64, 65, 129] {
        for (many, other) in [(131016, 141011), (141011, 131016)] {
            let mut body = String::new();
            for id in 1..n {
                body += &row(many, "試験市", id, "本町");
            }
            // The lone municipality either arrives last or is outranked.
            let other_row = row(other, "試験市", 1, "本町").replace("false,1,", "false,2,");
            let bytes = fixture(&format!("{body}{other_row}")).unwrap().bytes;
            let dict = Dict::open_verified(&bytes).unwrap();
            COUNT.store(0, Relaxed);
            let r = dict.geocode("試験市本町1");
            assert_eq!(COUNT.load(Relaxed), 0);
            assert!(
                matches!(r.status,GeocodeStatus::Ambiguous(a) if a.reason==AmbiguityReason::MultipleMunicipalities && u32::from(a.total_candidate_count)==n)
            );
        }
        let mut body = String::new();
        for id in 1..n {
            body += &row(131016, "試験市", id, "本町").replace("false,1,", "false,2,");
        }
        body += &row(141011, "試験市本町", 0, "");
        let bytes = fixture(&body).unwrap().bytes;
        let dict = Dict::open_verified(&bytes).unwrap();
        COUNT.store(0, Relaxed);
        let r = dict.geocode("試験市本町1");
        assert_eq!(COUNT.load(Relaxed), 0);
        let GeocodeStatus::Ambiguous(a) = r.status else {
            panic!()
        };
        assert_eq!(a.reason, AmbiguityReason::MultipleMunicipalities);
        assert_eq!(u32::from(a.total_candidate_count), n);
        assert_eq!(a.candidates.len(), 16);
        let first = &a.candidates.first().unwrap().resolved;
        assert_eq!(first.lg_code, 141011);
        assert_eq!(first.match_level, MatchLevel::Block);
    }
}
