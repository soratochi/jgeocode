use MatchLevel::*;
use WarningFlags as W;
use jgeocode_core::*;
fn mini() -> Vec<u8> {
    jgeocode_builder::build("../../eval/fixtures/mini_dict")
        .unwrap()
        .bytes
}
#[test]
fn ambiguity_and_depth() {
    let data = mini();
    let d = Dict::open_verified(&data).unwrap();
    let GeocodeStatus::Ambiguous(a) = d.geocode("中央区本町1-1").status else {
        panic!()
    };
    assert_eq!(a.total_candidate_count, 2);
    assert_eq!(
        a.candidates
            .iter()
            .map(|x| x.resolved.machiaza_id.unwrap().0)
            .collect::<Vec<_>>(),
        [106, 107]
    );
    assert_eq!(
        a.candidates
            .iter()
            .map(|x| x.resolved.match_level)
            .collect::<Vec<_>>(),
        [Block, Town]
    );
    for input in ["北山村試験町2-8-1", "京都市中京区亀屋町1"] {
        let GeocodeStatus::Ambiguous(a) = d.geocode(input).status else {
            panic!("{input}")
        };
        assert_eq!(a.reason, AmbiguityReason::MultipleTowns)
    }
    assert_eq!(MachiazaId(12).to_string(), "0000012");
}
#[test]
fn regional_and_numeric_guards() {
    let data = mini();
    let d = Dict::open_verified(&data).unwrap();
    for (input, level, tail, w) in [
        (
            "新宿区西新宿２番地８号",
            Municipality,
            "西新宿２番地８号",
            W::PREF_INFERRED,
        ),
        (
            "新宿区西新宿2号",
            Municipality,
            "西新宿2号",
            W::PREF_INFERRED,
        ),
        (
            "新宿区西新宿2地割",
            Municipality,
            "西新宿2地割",
            W::PREF_INFERRED,
        ),
        (
            "新宿区西新宿2丁目八番一号　　㈱パークＡ",
            Rsdt,
            "㈱パークＡ",
            W::PREF_INFERRED,
        ),
        (
            "新宿区西新宿2-4294967296",
            Town,
            "4294967296",
            W::BLOCK_NOT_FOUND,
        ),
        (
            "新宿区西新宿2-8-4294967296",
            Block,
            "4294967296",
            W::RSDT_NOT_FOUND,
        ),
        (
            "八王子市中央百二十三番地の一〇五",
            Block,
            "",
            W::PREF_INFERRED,
        ),
        ("八王子市中央十〇", Town, "十〇", W::BLOCK_NOT_FOUND),
        ("八王子市本町東1-2", Block, "", W::PREF_INFERRED),
        ("八王子市本町1", Block, "", W::OAZA_OMITTED),
        ("大阪市本町2", Block, "", W::WARD_INFERRED),
        (
            "札幌市中央区北1条西2-3-4",
            Block,
            "",
            W::CHOME_IMPLICIT_PARSED,
        ),
        (
            "札幌市中央区北一条西2-3-4",
            Block,
            "",
            W::CHOME_IMPLICIT_PARSED,
        ),
        (
            "京都市中京区通上ル東入る二筋目虎屋町566-1",
            Block,
            "",
            W::KYOTO_STREET_EXTRACTED,
        ),
        (
            "東京都存在しない市",
            Prefecture,
            "存在しない市",
            W::MUNI_NOT_FOUND,
        ),
        ("北山村試験町", Town, "", W::GUN_OMITTED),
        ("北山村試験町二丁目8-1", Rsdt, "", W::GUN_OMITTED),
    ] {
        let r = d.geocode(input);
        let GeocodeStatus::Resolved(ref a) = r.status else {
            panic!("{input} {r:?}")
        };
        assert_eq!((a.match_level, a.residual), (level, tail), "{input} {r:?}");
        assert!(r.warnings.contains(w), "{input} {r:?}");
    }
}
#[test]
fn unicode_offsets() {
    let bytes = mini();
    let mut unaligned = vec![0];
    unaligned.extend(bytes);
    let d = Dict::open_verified(&unaligned[1..]).unwrap();
    let mut seed = 1u32;
    for i in 0..520 {
        let mut input = format!("新宿区西新宿2-8-1 {}", "a".repeat(i));
        for _ in 0..24 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            input.push(char::from_u32(seed % 0x110000).unwrap_or('🙂'))
        }
        let GeocodeStatus::Resolved(a) = d.geocode(&input).status else {
            panic!()
        };
        assert_eq!(
            input
                .get(a.matched_raw.len()..)
                .and_then(|tail| tail.strip_prefix(' ')),
            Some(a.residual)
        );
        assert_eq!(a.match_level, Rsdt);
    }
    let long = format!("東京都新宿区西新宿2-8-1 {}", "🙂\u{301}ー".repeat(5000));
    let GeocodeStatus::Resolved(a) = d.geocode(&long).status else {
        panic!()
    };
    assert_eq!(a.residual, long.split_once(' ').unwrap().1);
}
#[cfg(feature = "mmap")]
#[test]
fn mapped() {
    use std::fs;
    let path = std::env::temp_dir().join(format!("jgeocode-{}-test.jagc", std::process::id()));
    let mut f = fs::File::create_new(&path).unwrap();
    std::io::Write::write_all(&mut f, &mini()).unwrap();
    drop(f);
    // SAFETY: private test file stays unchanged until d is dropped.
    let d = unsafe { Dict::open_mmap(&path) }.unwrap();
    let GeocodeStatus::Resolved(a) = d.geocode("新宿区西新宿2-8-1").status else {
        panic!()
    };
    assert_eq!(d.town_name(a.town_idx.unwrap()), Some("西新宿二丁目"));
    assert_eq!(d.municipality_name(a.muni_idx), Some("東京都新宿区"));
    drop(d);
    fs::remove_file(path).unwrap()
}
