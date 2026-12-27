use MatchLevel::*;
use WarningFlags as W;
use jgeocode_core::*;
fn data() -> Vec<u8> {
    jgeocode_builder::build("../../eval/fixtures/mini_dict")
        .unwrap()
        .bytes
}
fn check<'i>(d: &Dict, s: &'i str, level: MatchLevel) -> (ResolvedAddress<'i>, W) {
    let r = d.try_forward(s).unwrap();
    let GeocodeStatus::Resolved(a) = r.status else {
        panic!("{s} {r:?}")
    };
    assert_eq!(a.match_level, level, "{s} {a:?}");
    assert!(s.starts_with(a.matched_raw) && s.ends_with(a.residual));
    (a, r.warnings)
}
#[test]
fn floors_and_residual() {
    let b = data();
    let d = Dict::open_verified(&b).unwrap();
    for suffix in [
        "階", "F", "ｆ", "A", "番街", "ゴウ", "丁目", "番", "号室", "号館", "号棟", "番館", "棟",
        "室", "ビル", "階建",
    ] {
        let s = format!("新宿区西新宿2-8-1{suffix}");
        let (a, w) = check(&d, &s, Block);
        assert!(a.rsdt_num.is_none());
        assert!(w.contains(W::TRAILING_NUMERIC_RESIDUAL));
        assert_eq!(a.matched_raw, "新宿区西新宿2-8");
        assert_eq!(a.residual, format!("1{suffix}"))
    }
    for (tail, raw, res, l) in [
        ("8-1-101", "8-1", "101", Rsdt),
        ("8-1の101号室", "8-1", "101号室", Rsdt),
        ("8-1 パークタワー305", "8-1", "パークタワー305", Rsdt),
        ("8番1号", "8番1号", "", Rsdt),
    ] {
        let text = format!("新宿区西新宿2-{tail}");
        let (a, _) = check(&d, &text, l);
        assert_eq!(a.matched_raw, format!("新宿区西新宿2-{raw}"));
        assert_eq!(a.residual, res)
    }
    let (a, _) = check(&d, "新宿区西新宿2-9999999999999-1", Town);
    assert_eq!(a.matched_raw, "新宿区西新宿2");
    assert_eq!(a.residual, "9999999999999-1");
    let (a, _) = check(&d, "東京都新宿区西新宿", Municipality);
    assert_eq!(a.residual, "西新宿");
}
#[test]
fn boundaries() {
    let b = data();
    let d = Dict::open_verified(&b).unwrap();
    for (s, l) in [
        ("東京都 新宿区 西新宿 2-8-1", Rsdt),
        ("千葉県千葉市 中央区本町1-1", Block),
        ("和歌山県 東牟婁郡 北山村 試験町二丁目 8-1", Rsdt),
        ("京都市中京区烏丸通御池上ル 虎屋町566-1", Block),
        ("北海道札幌市中央区北01条西02丁目03-04", Block),
    ] {
        for sep in [" ", "　", "\t"] {
            let (_, w) = check(&d, &s.replace(' ', sep), l);
            assert!(!w.contains(W::WARD_INFERRED))
        }
    }
    for street in ["566上ル", "５６６・ 上ル", "五六六上ル"] {
        check(
            &d,
            &format!("京都市中京区{street}虎屋町566-1"),
            Municipality,
        );
    }
    for code in (0x200b..=0x200f)
        .chain(0x202a..=0x202e)
        .chain(0x2066..=0x2069)
        .chain([0xad, 0x180e, 0x2060, 0xfe0f, 0xfeff])
    {
        let (_, w) = check(
            &d,
            &format!("新宿区西{}新宿2-8-1", char::from_u32(code).unwrap()),
            Rsdt,
        );
        assert!(w.contains(W::INVISIBLE_CHAR_STRIPPED))
    }
    let (a, w) = check(&d, "新宿区西新宿2-8-1 パーク", Rsdt);
    assert_eq!(a.residual, "パーク");
    assert!(!w.contains(W::INVISIBLE_CHAR_STRIPPED))
}
#[test]
fn ranking() {
    let b = data();
    let d = Dict::open_verified(&b).unwrap();
    for (s, id) in [
        ("中央区本町2", 107),
        ("京都市中京区亀屋町2", 118),
        ("北山村試験町2-8-1", 112),
    ] {
        let GeocodeStatus::Ambiguous(a) = d.geocode(s).status else {
            panic!()
        };
        assert_eq!(a.total_candidate_count, 2);
        assert_eq!(a.candidates[0].resolved.machiaza_id, Some(MachiazaId(id)))
    }
}
#[test]
fn repeated() {
    let b = data();
    let d = Dict::open_verified(&b).unwrap();
    for c in "一二三四五六七八九〇十百千万あ".chars() {
        for n in [200, 10000] {
            let s = c.to_string().repeat(n);
            let r = d.try_forward(&s).unwrap();
            assert!(matches!(r.status, GeocodeStatus::Unresolved(_)));
            assert_eq!(r.input_byte_len as usize, s.len());
        }
    }
}
