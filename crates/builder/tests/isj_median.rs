use jgeocode_builder::{SpatialValidator, build_with_validator};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;

struct Area;
impl SpatialValidator for Area {
    fn contains(&self, _: u32, _: f64, x: f64) -> bool {
        x < 140.0
    }
}

#[test]
fn polygon_then_abr_then_local_median() {
    let dir = std::env::temp_dir().join(format!("median-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut previous = None;
    for reverse in [false, true] {
        let mut files = vec![];
        let mut add = |kind: &str, data: &str| {
            let file = format!("{kind}.csv");
            let mut lines = data.lines().collect::<Vec<_>>();
            if reverse {
                lines[1..].reverse()
            }
            let bytes = lines.join("\n");
            fs::write(dir.join(&file), &bytes).unwrap();
            files.push(json!({"file":file,"kind":kind,"url":"https://example.org/sample","snapshot":20260101,"sha256":format!("{:x}",Sha256::digest(bytes.as_bytes()))}));
        };
        add(
            "mt_city",
            "lg_code,pref,city,ward
131016,東京都,千代田区,",
        );
        add(
            "mt_town",
            "lg_code,machiaza_id,oaza_cho,chome,koaza,rsdt_addr_flg
131016,0000001,甲町,,,1
131016,0000002,乙町,,,1
131016,0000003,丙町,,,1
131016,0000004,丁町,,,1
131016,0000005,戊町,,,1",
        );
        add(
            "mt_town_pos",
            "lg_code,machiaza_id,rep_lat,rep_lon
131016,0000002,35.60,139.6",
        );
        add(
            "mt_rsdtdsp_blk",
            "lg_code,machiaza_id,blk_id,blk_num
131016,0000001,A,1
131016,0000001,B,2
131016,0000001,C,3
131016,0000002,A,1
131016,0000002,B,2
131016,0000003,A,1
131016,0000003,B,2
131016,0000003,C,3
131016,0000003,D,4
131016,0000004,A,1
131016,0000005,A,1",
        );
        add(
            "mt_rsdtdsp_blk_pos",
            "lg_code,machiaza_id,blk_id,rep_lat,rep_lon
131016,0000001,A,35.60,139.6
131016,0000002,A,35.60,140.6
131016,0000004,A,35.60,140.6",
        );
        add(
            "isj_town",
            "市区町村コード,大字町丁目名,緯度,経度
13101,丙町,35.60,139.6
13101,丁町,35.60,139.6
13101,戊町,35.60,139.6",
        );
        // 丙: two outside points would move the median if included.
        // 戊: two points 8.88 km apart, both close to the midpoint.
        add(
            "isj_block",
            "都道府県名,市区町村名,大字・町丁目名,街区符号・地番,緯度,経度,住居表示フラグ
東京都,千代田区,甲町,2,35.64,139.6,1
東京都,千代田区,甲町,3,35.65,139.6,1
東京都,千代田区,乙町,2,35.61,139.6,1
東京都,千代田区,丙町,1,35.61,139.6,1
東京都,千代田区,丙町,2,35.90,139.6,1
東京都,千代田区,丙町,3,35.91,140.6,1
東京都,千代田区,丙町,4,35.92,140.6,1
東京都,千代田区,戊町,1,35.68,139.6,1",
        );
        fs::write(dir.join("source.json"),json!({"name":"sample","url":"https://example.org","snapshot":20260101,"license":"MIT","processing":"synthetic","files":files}).to_string()).unwrap();
        let result = build_with_validator(&dir, Some(&Area)).unwrap();
        let stats = &result.audit["stats"];
        assert_eq!(stats["isj_supplements"], 7);
        assert_eq!(stats["isj_supplements_town_rep_only"], 1);
        assert_eq!(stats["isj_supplements_no_abr_ref"], 5);
        assert_eq!(
            stats["quarantine_reasons"],
            json!({"polygon":2,"town_distance":1,"isj_median_distance":1})
        );
        assert!(
            result
                .quarantine
                .iter()
                .any(|r| r["lat"] == "35.90" && r["reason"] == "isj_median_distance")
        );
        if let Some(old) = previous.replace(stats.clone()) {
            assert_eq!(&old, stats);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}
