use jgeocode_builder::{SpatialValidator, build, build_with_validator};
use jgeocode_core::*;
const SAMPLE: &str = "../../eval/fixtures/abr_isj_sample";
fn hit<'a>(d: &Dict<'_>, s: &'a str) -> ResolvedAddress<'a> {
    let r = d.try_forward(s).unwrap();
    let GeocodeStatus::Resolved(a) = r.status else {
        panic!("{r:?}")
    };
    a
}
#[test]
fn partition_join_and_provenance() {
    let a = build(SAMPLE).unwrap();
    let b = build(SAMPLE).unwrap();
    assert_eq!(a.bytes, b.bytes);
    let d = Dict::open_verified(&a.bytes).unwrap();
    assert_eq!(
        d.header().content_xxh3_64,
        Dict::open_verified(&b.bytes)
            .unwrap()
            .header()
            .content_xxh3_64
    );
    let stats = &a.audit["stats"];
    for (k, v) in [
        ("municipalities", 2),
        ("parent_cities", 1),
        ("abolished", 1),
        ("future", 1),
        ("excluded_children", 2),
        ("system_mismatch", 1),
        ("towns", 8),
        ("blocks", 5),
        ("rsdt", 2),
        ("isj_supplements", 3),
        ("isj_collisions", 3),
        ("isj_existing", 1),
        ("isj_unmatched", 1),
        ("non_numeric_parcels", 1),
        ("max_primary", 65536),
        ("max_branch", 1024),
        ("primary_over_65535", 1),
        ("branch_over_1023", 1),
        ("abr_missing", 10),
        ("missing_coords", 7),
    ] {
        assert_eq!(stats[k], v, "{k}")
    }
    assert_eq!(stats["polygon_checked"], false);
    assert_eq!(d.municipality_name(0), Some("試験県例示市中央区"));
    assert_eq!(d.municipality_name(1), Some("試験県別市"));
    assert!(d.municipality_name(2).is_none());
    assert_eq!(hit(&d, "別市朝町1丁目").coord_source, CoordSource::None);
    let town = hit(&d, "例示市朝町1丁目");
    assert_eq!(town.coord_source, CoordSource::IsjSupplement);
    assert_eq!(town.coord.unwrap().lat_e7, 350020000);
    let block = hit(&d, "例示市中央区朝町1丁目8");
    assert_eq!(block.address_system, AddressSystem::JukyoHyoji);
    assert_eq!(block.coord_source, CoordSource::IsjSupplement);
    assert_eq!(block.coord.unwrap().lat_e7, 350030000);
    let house = hit(&d, "例示市中央区朝町1丁目8-1");
    assert_eq!(house.match_level, MatchLevel::Rsdt);
    assert_eq!(house.coord_source, CoordSource::None);
    assert!(house.coord.is_none());
    assert_eq!(
        hit(&d, "例示市中央区朝町1丁目9-2").coord_source,
        CoordSource::AbrRsdt
    );
    let parcel = hit(&d, "例示市中央区山町4-11");
    assert_eq!(parcel.address_system, AddressSystem::Chiban);
    assert_eq!(parcel.coord_source, CoordSource::IsjSupplement);
    let preserved = hit(&d, "例示市中央区山町");
    assert_eq!(preserved.coord_source, CoordSource::AbrTown);
    assert_eq!(preserved.coord.unwrap().lat_e7, 351000000);
    for s in [
        "例示市中央区双町",
        "例示市中央区遠町",
        "例示市中央区空町",
        "例示市中央区字重町",
    ] {
        assert_eq!(hit(&d, s).coord_source, CoordSource::None)
    }
}
#[test]
fn polygon_hook() {
    struct Reject;
    impl SpatialValidator for Reject {
        fn contains(&self, lg: u32, _: f64, _: f64) -> bool {
            assert_eq!(lg, 141011);
            false
        }
    }
    let a = build_with_validator(SAMPLE, Some(&Reject)).unwrap();
    assert_eq!(a.audit["stats"]["polygon_checked"], true);
    assert!(
        a.audit["stats"]["quarantine_reasons"]["polygon"]
            .as_u64()
            .unwrap()
            > 0
    );
    Dict::open_verified(&a.bytes).unwrap();
}
