use jgeocode_core::*;
use serde_json::Value;
use std::collections::BTreeSet;
const FIX: &str = "../../eval/fixtures/mini_dict";
fn bytes() -> Vec<u8> {
    jgeocode_builder::build(FIX).unwrap().bytes
}
#[test]
fn forward_golden() {
    let data = bytes();
    let d = Dict::open_verified(&data).unwrap();
    let mut ids = BTreeSet::new();
    let mut cats = BTreeSet::new();
    for line in include_str!("../../../eval/datasets/forward_golden.jsonl").lines() {
        let v: Value = serde_json::from_str(line).unwrap();
        let input = v["input"].as_str().unwrap();
        assert!(ids.insert(v["id"].as_str().unwrap().to_string()));
        cats.insert(v["category"].as_str().unwrap().to_string());
        let result = d.geocode(input);
        let mut codes = BTreeSet::new();
        let status = match &result.status {
            GeocodeStatus::Resolved(a) => {
                codes.insert(format!("{:06}", a.lg_code));
                assert_eq!(
                    v["expected_level"],
                    format!("{:?}", a.match_level),
                    "{line} {result:?}"
                );
                if let Some(id) = v["expected_machiaza_id"].as_u64() {
                    assert_eq!(a.machiaza_id, Some(MachiazaId(id as u32)), "{line}")
                }
                if let Some(r) = v["expected_residual"].as_str() {
                    assert_eq!(r, a.residual, "{line}")
                }
                assert_eq!(
                    v["expected_street_prefix"].as_str(),
                    a.street_prefix,
                    "{line}"
                );
                assert!(input.starts_with(a.matched_raw) && input.ends_with(a.residual));
                assert!(
                    input[a.matched_raw.len()..input.len() - a.residual.len()]
                        .chars()
                        .all(|c| c.is_whitespace() || "-－‐ーのノ–—−―‑ｰ﹣‒之".contains(c))
                );
                "Resolved"
            }
            GeocodeStatus::Ambiguous(a) => {
                assert!(a.total_candidate_count >= 2);
                for c in &a.candidates {
                    codes.insert(format!("{:06}", c.resolved.lg_code));
                }
                "Ambiguous"
            }
            GeocodeStatus::Unresolved(_) => "Unresolved",
        };
        assert_eq!(v["expected_status"], status, "{line} {result:?}");
        assert_eq!(v["expected_lg_codes"], serde_json::json!(codes), "{line}");
        for (key, expected) in [("required_warnings", true), ("forbidden_warnings", false)] {
            for flag in v[key].as_array().unwrap() {
                assert_eq!(
                    result
                        .warnings
                        .contains(WarningFlags::from_name(flag.as_str().unwrap()).unwrap()),
                    expected,
                    "{line} {result:?}"
                )
            }
        }
    }
    assert_eq!(ids.len(), 200);
    assert_eq!(cats.len(), 10)
}
#[test]
fn reproducible() {
    let data = bytes();
    assert_eq!(data, bytes());
    let d = Dict::from_bytes(&data).unwrap();
    for _ in 0..1000 {
        let r = d.geocode("東京都新宿区西新宿2-8-1");
        assert_eq!(r.warnings, WarningFlags::CHOME_IMPLICIT_PARSED);
        let GeocodeStatus::Resolved(a) = r.status else {
            panic!()
        };
        assert_eq!(a.lg_code, 131041);
        assert_eq!(
            a.coord,
            Some(CoordE7 {
                lat_e7: 350001005,
                lon_e7: 1390002008
            })
        )
    }
}
#[test]
fn reverse_boundary() {
    let data = bytes();
    let d = Dict::from_bytes(&data).unwrap();
    let status = d.reverse(35., 139., Default::default()).status;
    #[cfg(feature = "reverse")]
    assert!(matches!(status, ReverseStatus::Unsupported));
    #[cfg(not(feature = "reverse"))]
    assert!(matches!(status, ReverseStatus::FeatureDisabled));
    assert!(matches!(
        d.geocode("八王子市三崎町4-11").status,
        GeocodeStatus::Resolved(_)
    ))
}
