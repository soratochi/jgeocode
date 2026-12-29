use SectionKind::*;
use jgeocode_core::{Dict, GeocodeStatus, ReverseStatus};
use jgeocode_format::*;
const FIX: &str = "../../eval/fixtures/mini_dict";
fn mini() -> Vec<u8> {
    jgeocode_builder::build(FIX).unwrap().bytes
}
#[test]
fn t_fmt_01() {
    assert_eq!(size_of::<FileHeader>(), 64);
    assert_eq!(std::mem::offset_of!(FileHeader, header_crc32), 60);
    assert_eq!(size_of::<SectionEntry>(), 32);
    assert_eq!(size_of::<SubHeader>(), 64);
    for a in [
        align_of::<FileHeader>(),
        align_of::<SectionEntry>(),
        align_of::<DaNode>(),
        align_of::<PostingSlice>(),
        align_of::<TownPosting>(),
        align_of::<ChomeEntry>(),
        align_of::<CoordE7>(),
        align_of::<SubHeader>(),
    ] {
        assert_eq!(a, 8)
    }
    assert_eq!((size_of::<VertexI16>(), align_of::<VertexI16>()), (4, 2));
}
#[test]
fn t_fmt_02() {
    let mut data = mini();
    for i in 0..60 {
        data[i] ^= 1;
        assert!(matches!(
            Dict::open(&data),
            Err(HeaderError::InvalidMagic | HeaderError::CrcMismatch)
        ));
        data[i] ^= 1
    }
}
#[test]
fn t_fmt_03() {
    let mut data = mini();
    *data.last_mut().unwrap() ^= 1;
    assert!(Dict::open(&data).is_ok());
    assert!(matches!(
        Dict::open_verified(&data),
        Err(HeaderError::ContentHashMismatch)
    ));
}
#[test]
fn t_fmt_04() {
    let data = mini();
    let d = Dict::open_verified(&data).unwrap();
    let GeocodeStatus::Resolved(a) = d.geocode("東京都小笠原村106160-2048").status else {
        panic!()
    };
    assert_eq!((a.block_num, a.block_sub), (Some(106160), Some(2048)));
    let table: &[CoordE7] = bytemuck::cast_slice(d.section(CoordOverflow).unwrap());
    assert_eq!(
        a.coord,
        Some(CoordE7 {
            lat_e7: 351000000,
            lon_e7: 1390002000
        })
    );
    assert_eq!(a.coord, decode_coord_e7(0, 0, 5, 0, 0, 10, table));
    assert_eq!(decode_coord_e7(0, 0, 1, 0, 0, 10, table), None);
    assert_eq!(decode_coord_e7(0, 0, 5, -1, -1, 10, table), None);
}
#[test]
fn t_fmt_05() {
    let data = mini();
    let d = Dict::open(&data).unwrap();
    assert_eq!(d.header().profile_flags & ProfileFlags::HAS_REV.bits(), 0);
    assert!(matches!(
        d.geocode("新宿区西新宿2-8-1").status,
        GeocodeStatus::Resolved(_)
    ));
    let status = d.reverse(35., 139., Default::default()).status;
    // Workspace tests can unify dev-dependency features. Core tests assert the exact variant.
    assert!(matches!(
        status,
        ReverseStatus::Unsupported | ReverseStatus::FeatureDisabled
    ));
}
#[test]
fn t_fmt_06() {
    let data = mini();
    let d = Dict::open_verified(&data).unwrap();
    fn odd<T: bytemuck::Pod>() {
        for n in [1u32, 3, 5, 7] {
            let mut buf = [0u64; 32];
            let data: &mut [u8] = bytemuck::cast_slice_mut(&mut buf);
            let h: &mut SubHeader = bytemuck::from_bytes_mut(&mut data[..64]);
            h.offsets[0] = 64;
            h.counts[0] = n;
            h.offsets[1] = (64 + n * size_of::<T>() as u32).next_multiple_of(64);
            h.counts[1] = n;
            for i in 0..2 {
                let v = column::<T>(data, i).unwrap();
                assert_eq!(v.len(), n as usize);
                assert_eq!(v.as_ptr().align_offset(8), 0)
            }
        }
    }
    odd::<u8>();
    odd::<u16>();
    odd::<i16>();
    odd::<u32>();
    odd::<i32>();
    odd::<u64>();
    odd::<StrSpan>();
    odd::<PostingSlice>();
    odd::<TownPosting>();
    odd::<DaNode>();
    odd::<CoordE7>();
    odd::<ChomeEntry>();
    for k in [TrieMuni, TrieTown, MuniTable, TownSoA, BlockSoA, RsdtSoA] {
        let bytes = d.section(k).unwrap();
        let h: &SubHeader = bytemuck::try_from_bytes(&bytes[..64]).unwrap();
        for (&o, &n) in h.offsets.iter().zip(&h.counts) {
            if o != 0 {
                assert_eq!(o % 64, 0);
                assert!(o as usize <= bytes.len() || n == 0)
            }
        }
    }
}
#[test]
fn t_fmt_07() {
    use std::fmt::Write;
    let dir = std::env::temp_dir().join(format!("jgeocode-fmt07-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut csv = String::from(
        include_str!("../../../eval/fixtures/mini_dict/abr.csv")
            .lines()
            .next()
            .unwrap(),
    );
    for (i, code) in (10000..480000)
        .filter(|&x| validate_lg_code(x))
        .take(257)
        .enumerate()
    {
        for (id, name) in ["", "本町", "本町一丁目", "本町東"].iter().enumerate() {
            write!(
                &mut csv,
                "\n{code},北海道,,テスト{i}市,,{id},{name},,,,false,1,0,,,,,,,,"
            )
            .unwrap()
        }
    }
    std::fs::write(dir.join("abr.csv"), csv).unwrap();
    std::fs::write(dir.join("source.json"),r#"{"name":"synthetic","snapshot":20261227,"license":"MIT","url":"local:test","processing":"fixture"}"#).unwrap();
    let bytes = jgeocode_builder::build(&dir).unwrap().bytes;
    std::fs::remove_file(dir.join("abr.csv")).unwrap();
    std::fs::remove_file(dir.join("source.json")).unwrap();
    std::fs::remove_dir(dir).unwrap();
    let d = Dict::open_verified(&bytes).unwrap();
    let trie = Trie::<TownPosting>::read(d.section(TrieTown).unwrap()).unwrap();
    let m = d.section(MuniTable).unwrap();
    let roots = column::<u32>(m, 3).unwrap();
    for i in [0, 256] {
        assert_eq!(column::<u32>(m, 4).unwrap()[i], 4 * i as u32);
        for (s, ids) in [
            ("本町", vec![1]),
            ("本町一丁目", vec![1, 2]),
            ("本町東", vec![1, 3]),
        ] {
            let mut got = vec![];
            trie.prefixes(roots[i], s, |_, _, posts| {
                got.extend(posts.iter().map(|p| p.target_id - 4 * i as u32))
            });
            assert_eq!(got, ids)
        }
        let input = format!("テスト{i}市1");
        let GeocodeStatus::Resolved(a) = d.geocode(&input).status else {
            panic!()
        };
        assert_eq!(a.town_idx, Some(i as u32 * 4))
    }
}
#[test]
fn t_fmt_08() {
    for n in [342081, 261043, 304065, 134025] {
        assert!(!validate_lg_code(n))
    }
    for n in [342084, 261041, 304271, 134210] {
        assert!(validate_lg_code(n))
    }
}
#[test]
fn bounds_and_csr() {
    let h = *Dict::open(&mini()).unwrap().header();
    for len in 0..64 {
        assert_eq!(seal(&mut vec![0; len], h), Err(HeaderError::Bounds))
    }
    for (align, len) in [(13, 0), (6, u64::MAX)] {
        let mut data = mini();
        data[68] = align;
        data[88..96].copy_from_slice(&len.to_le_bytes());
        data[80..88].copy_from_slice(&len.to_le_bytes());
        assert!(Dict::open(&data).is_err())
    }
    let mut data = mini();
    let d = Dict::open(&data).unwrap();
    let h = *d.header();
    let offsets = column::<u32>(d.section(BlockSoA).unwrap(), 4).unwrap();
    let off = offsets.as_ptr() as usize - data.as_ptr() as usize;
    drop(d);
    data[off + 4..off + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    seal(&mut data, h).unwrap();
    assert!(matches!(
        Dict::open_verified(&data),
        Err(HeaderError::InvalidCsr)
    ))
}

#[test]
fn lite_latitude_index_is_optional_and_validated_even_on_fast_open() {
    let source = "../../eval/fixtures/reverse_dict";
    let build = |lite| {
        jgeocode_builder::build_profile(source, lite, None)
            .unwrap()
            .bytes
    };
    assert!(
        Dict::open_verified(&build(false))
            .unwrap()
            .section(TownLatIndex)
            .is_err()
    );
    let b = build(true);
    let (h, dir) = inspect(&b, true).unwrap();
    let i = dir
        .iter()
        .position(|s| s.section_id == TownLatIndex as u16)
        .unwrap();
    let off = dir[i].offset as usize;
    let offsets = column::<u32>(&b[off..], 0).unwrap();
    let ids = column::<u16>(&b[off..], 1).unwrap();
    assert_eq!(offsets.last().copied().unwrap() as usize, ids.len());
    let col1 = off + u32::from_le_bytes(b[off + 4..off + 8].try_into().unwrap()) as usize;
    for (at, value) in [
        (off + 4, 65u32),
        (off + 4, 64),
        (off + 64, 1),
        (off + 68, u32::MAX),
        (col1, u32::MAX),
    ] {
        let mut corrupt = b.clone();
        corrupt[at..at + 4].copy_from_slice(&value.to_le_bytes());
        seal(&mut corrupt, h).unwrap();
        assert!(Dict::open(&corrupt).is_err());
        assert!(Dict::open_verified(&corrupt).is_err());
    }
    let mut legacy = b.clone();
    legacy[64 + i * 32..66 + i * 32].copy_from_slice(&500u16.to_le_bytes());
    seal(&mut legacy, h).unwrap();
    let old = Dict::open_verified(&legacy).unwrap();
    assert!(old.section(TownLatIndex).is_err());
}
