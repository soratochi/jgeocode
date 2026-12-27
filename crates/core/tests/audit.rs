mod common;
use common::*;
use jgeocode_core::*;
use jgeocode_format::{SectionKind::*, TownPosting, Trie, column, seal};
use proptest::prelude::*;
fn mini() -> Vec<u8> {
    jgeocode_builder::build("../../eval/fixtures/mini_dict")
        .unwrap()
        .bytes
}
#[test]
fn differential() {
    let keys = ["本町", "本町東", "本町一丁目", "ABC"];
    let mut body = row(131016, "千代田区", 1, "A");
    for (i, k) in ["本町", "本町東", "本町一丁目", "ａｂＣ"]
        .iter()
        .enumerate()
    {
        body += &row(131041, "新宿区", i as u32 + 1, k)
    }
    let b = fixture(&body).unwrap().bytes;
    let d = Dict::open_verified(&b).unwrap();
    let t = Trie::<TownPosting>::read(d.section(TrieTown).unwrap()).unwrap();
    let root = column::<u32>(d.section(MuniTable).unwrap(), 3).unwrap()[1];
    for key in keys {
        for i in key.char_indices().map(|(i, _)| i).chain([key.len()]) {
            for x in ["", "@", "@@", "A", "東", "!"] {
                let input = format!("{}{x}{}1", &key[..i], &key[i..]);
                let mut got = vec![];
                t.prefixes(root, &input, |len, _, _| got.push(&input[..len]));
                let mut expected = keys
                    .into_iter()
                    .filter(|k| input.starts_with(k))
                    .collect::<Vec<_>>();
                expected.sort_by_key(|k| k.len());
                assert_eq!(got, expected, "{input}")
            }
        }
    }
    for input in ["東京都新宿区@本町1", "東京都新宿区@@本町1"] {
        assert!(
            matches!(d.geocode(input).status,GeocodeStatus::Resolved(a) if a.match_level==MatchLevel::Municipality)
        )
    }
    let GeocodeStatus::Resolved(a) = d.geocode("新宿区ａｂＣ1").status else {
        panic!()
    };
    assert_eq!(d.town_name(a.town_idx.unwrap()), Some("ａｂＣ"));
}
#[test]
fn conflicts() {
    let a = row(131041, "新宿区", 1, "Ａ町");
    let b = fixture(&(a.clone() + &row(131041, "新宿区", 2, "A町")))
        .unwrap()
        .bytes;
    let d = Dict::open_verified(&b).unwrap();
    for s in ["東京都新宿区Ａ町1", "東京都新宿区A町1"] {
        let GeocodeStatus::Ambiguous(r) = d.geocode(s).status else {
            panic!()
        };
        assert_eq!(r.total_candidate_count, 2);
        assert_eq!(
            r.candidates
                .iter()
                .map(|c| (c.resolved.machiaza_id.unwrap().0, c.resolved.match_level))
                .collect::<Vec<_>>(),
            [(1, MatchLevel::Block), (2, MatchLevel::Block)]
        )
    }
    for bad in [
        a.replace("新宿区", "別区"),
        a.replace("Ａ町", "別町").replace(",false,1,", ",false,2,"),
        a.replace("false", "true"),
        a.replace("350001000", "350001111"),
        a.replace("350000000", "350001000"),
    ] {
        for body in [a.clone() + &bad, bad + &a] {
            let err = fixture(&body).err().unwrap().to_string();
            assert!(err.contains("lines 2 and 3"), "{err}")
        }
    }
}
#[test]
fn structure() {
    let data = mini();
    let d = Dict::open_verified(&data).unwrap();
    for (k, i, j, val) in [
        (TownSoA, 4, 0, None),
        (MuniTable, 3, 3, Some(0)),
        (BlockSoA, 3, 0, Some(12)),
        (TownSoA, 3, 0, Some(0)),
        (TownSoA, 5, 0, Some(0)),
        (TrieTown, 2, 0, Some(999999)),
        (MuniTable, 3, 3, Some(1)),
    ] {
        let mut b = data.clone();
        let sec = d.section(k).unwrap();
        let o = sec.as_ptr() as usize - data.as_ptr() as usize;
        if let Some(n) = val {
            let off =
                o + u32::from_le_bytes(sec[4 * i..4 * i + 4].try_into().unwrap()) as usize + 4 * j;
            if i == 5 || k == BlockSoA {
                b[off] = n as u8
            } else {
                b[off..off + 4].copy_from_slice(&u32::to_le_bytes(n))
            }
        } else {
            b.copy_within(o + 12..o + 16, o + 16)
        }
        seal(&mut b, *d.header()).unwrap();
        assert!(Dict::open(&b).is_ok());
        assert!(Dict::open_verified(&b).is_err(), "{k:?} {i}")
    }
    let mut b = data.clone();
    let o = d.section(TownSoA).unwrap().as_ptr() as usize - data.as_ptr() as usize;
    b[o..o + 4].fill(0);
    let fast = Dict::open(&b).unwrap();
    assert!(fast.try_forward("新宿区").is_err());
    assert!(d.try_forward("unknown").is_ok())
}
#[test]
fn suffixes() {
    use MatchLevel::*;
    let bytes = mini();
    let d = Dict::open_verified(&bytes).unwrap();
    for (input, level, tail) in [
        ("京都府", Prefecture, ""),
        ("京都府未知市", Prefecture, "未知市"),
        ("八王子市ヶ丘1丁目2-3", Block, ""),
        ("八王子市ヶ丘一丁目2-3", Block, ""),
        ("八王子市三崎町4 11号室", Town, "11号室"),
        ("新宿区西新宿2-8-1号館", Block, "1号館"),
        ("新宿区西新宿2-8-1番館", Block, "1番館"),
        ("新宿区西新宿2-8 1号", Block, "1号"),
        ("新宿区西新宿2-8番1号", Rsdt, ""),
    ] {
        let r = d.try_forward(input).unwrap();
        let GeocodeStatus::Resolved(a) = r.status else {
            panic!("{input}")
        };
        assert_eq!((a.match_level, a.residual), (level, tail), "{input}");
        if !tail.is_empty() && level != Prefecture {
            assert!(r.warnings.contains(WarningFlags::TRAILING_NUMERIC_RESIDUAL))
        }
    }
    assert!(matches!(
        d.geocode("京都タワー").status,
        GeocodeStatus::Unresolved(_)
    ))
}
#[test]
fn unicode() {
    let bytes = mini();
    let d = Dict::open_verified(&bytes).unwrap();
    proptest!(|(s in any::<String>(),pad in 470usize..520)|{
    for input in [s.clone(),format!("新宿区西新宿2-8-1 {s}"),format!("{}新宿区西新宿2-8-1{s}"," ".repeat(pad)),format!("新宿区西{s}新宿2-8-1")]{
    let check=|a:ResolvedAddress|{
    let end=a.matched_raw.len();let start=input.len()-a.residual.len();
    assert_eq!(input.get(..end),Some(a.matched_raw));assert_eq!(input.get(start..),Some(a.residual));
    assert!(input.get(end..start).unwrap().chars().all(|c|c.is_whitespace()||c.is_control()||"-のノ\u{200b}\u{feff}".contains(c)));
    };
    match d.try_forward(&input).unwrap().status{GeocodeStatus::Resolved(a)=>check(a),GeocodeStatus::Ambiguous(a)=>for c in a.candidates{check(c.resolved)},_=>{}}
    }
    });
}
