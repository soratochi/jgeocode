pub mod boundary;
pub mod compact;
#[cfg(not(target_endian = "little"))]
compile_error!("little-endian target required");
use bytemuck::{Pod, Zeroable};
pub const MAGIC: [u8; 4] = *b"JAGC";
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct FileHeader {
    pub magic: [u8; 4],     // "JAGC"
    pub format_major: u16,  // 破壊的変更でインクリメント
    pub format_minor: u16,  // 後方互換の追加セクション等
    pub profile_flags: u32, // bit0:HAS_BLOCK, bit1:HAS_RSDT, bit2:HAS_REV, bit3:CHUNKED
    pub section_count: u16,
    pub reserved0: u16,
    pub total_file_size: u64,
    pub abr_snapshot_yyyymmdd: u32, // ABR原典基準日（例: 20261201）
    pub isj_fiscal_year: u16,       // 位置参照情報年度（例: 2025）
    pub poly_fiscal_year: u16,      // 自治体ポリゴン年度
    pub build_unix_sec: u64,
    pub content_xxh3_64: u64, // 64..total_file_size の全バイト列XXH3
    pub reserved1: [u8; 12],  // 将来拡張用予約領域（0埋め）
    pub header_crc32: u32,    // 0..60バイト全体（reserved1含む）のCRC32
}
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SectionEntry {
    pub section_id: u16, // SectionKind
    pub codec: u8,       // 0=Raw(ゼロコピー), 1=ZstdFrame, 2=ZstdChunked
    pub flags: u8,       // bit0: HOT_PRELOAD (madvise WILLNEED対象)
    pub align_pow2: u8,  // デフォルト 6 (64バイト整列)
    pub reserved: [u8; 3],
    pub offset: u64,     // ファイル先頭からのオフセット
    pub stored_len: u64, // ディスク上のバイト数
    pub raw_len: u64,    // 展開後のバイト数（計32バイト固定）
}
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct DaNode {
    pub base: i32, // 0x00終端遷移先の葉ノードで base < 0（ビット反転でスライステーブルのインデックス）
    pub check: u32, // 親ノードID（空きノードは u32::MAX、ルートノードは 1、0はセンチネル予約）
}
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct PostingSlice {
    pub offset: u32, // ポスティング配列の開始位置
    pub count: u16,  // 候補件数（1なら一意、2以上なら曖昧候補）
    pub flags: u16,  // bit0: 省略キー(県名抜け等), bit1: 旧表記/通称エイリアス
}
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct TownPosting {
    pub target_id: u32,   // town_idx または ChomeTable の開始オフセット
    pub entry_flags: u16, // bit0: IS_ALIAS, bit1: CHOME_STEM, bit2: AMBIGUOUS
    pub chome_count: u16, // CHOME_STEM時の ChomeEntry 数（0なら通常町字確定）
}
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ChomeEntry {
    pub chome_num: u16, // 丁目数値（例: 2）
    pub reserved: u16,
    pub town_idx: u32, // 対応する TownSoA のインデックス
}
pub const FLAG_COORD_OVERFLOW: u8 = 1 << 0;
pub const COORD_SOURCE_MASK: u8 = 0b0000_1110;
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct CoordE7 {
    pub lat_e7: i32,
    pub lon_e7: i32,
}
#[inline]
pub fn decode_coord_e7(
    parent_lat_e7: i32,
    parent_lon_e7: i32,
    flags: u8,
    dlat: i16,
    dlon: i16,
    scale_mul: i32, // Blockなら 10 (1e-6 -> 1e-7)、Rsdtなら 1
    overflow_table: &[CoordE7],
) -> Option<CoordE7> {
    if (flags & COORD_SOURCE_MASK) == 0 {
        return None; // 座標欠損（未登録）
    }
    if (flags & FLAG_COORD_OVERFLOW) != 0 {
        let idx = ((dlon as u16 as u32) << 16) | (dlat as u16 as u32);
        return overflow_table.get(idx as usize).copied();
    }
    Some(CoordE7 {
        lat_e7: parent_lat_e7.checked_add((dlat as i32).checked_mul(scale_mul)?)?,
        lon_e7: parent_lon_e7.checked_add((dlon as i32).checked_mul(scale_mul)?)?,
    })
}
impl CoordE7 {
    pub fn to_f64(self) -> (f64, f64) {
        (self.lat_e7 as f64 * 1e-7, self.lon_e7 as f64 * 1e-7)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct VertexI16 {
    pub dx_e7: i16,
    pub dy_e7: i16,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct StrSpan {
    pub offset: u32,
    pub len: u16,
    pub flags: u16,
}

#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SubHeader {
    pub offsets: [u32; 8],
    pub counts: [u32; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum SectionKind {
    Metadata = 2,
    StringPool,
    TrieMuni,
    TrieTown,
    ChomeTable,
    MuniTable,
    TownSoA,
    BlockSoA,
    RsdtSoA,
    CoordOverflow,
    GridL1,
    GridL2,
    BoundaryGeom,
    RevPoints,
    ZstdDict,
    ChunkIndex,
    /// Optional v1 Lite CSR: u32 offsets and latitude-ordered local row IDs.
    /// IDs are u16 unless any municipality has more than 65536 town rows.
    TownLatIndex,
    /// Raw v2 compact municipality directory + 32-key front-coded buckets.
    TrieTownFC,
}
bitflags::bitflags! {
#[derive(Debug,Clone,Copy)]
pub struct ProfileFlags:u32{const HAS_BLOCK=1;const HAS_RSDT=2;const HAS_REV=4;const CHUNKED=8;const COMPACT=16;}
}
pub const PREF_OMITTED: u16 = 1;
pub const WARD_OMITTED: u16 = 4;
pub const GUN_OMITTED: u16 = 8;
pub const IS_ALIAS: u16 = 1;
pub const CHOME_STEM: u16 = 2;
pub const AMBIGUOUS: u16 = 4;
pub const OAZA_OMITTED: u16 = 8;
pub const CHOME_ARABIC: u16 = 16;
pub const HAS_KYOTO_TOORINA: u16 = 1;
pub const HAS_HOKKAIDO_JO: u16 = 2;

pub fn validate_lg_code(code: u32) -> bool {
    if !(10000..480000).contains(&code) {
        return false;
    }
    let mut v = code / 10;
    let mut sum = 0;
    for weight in 2..=6 {
        sum += v % 10 * weight;
        v /= 10
    }
    (11 - sum % 11) % 10 == code % 10
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum HeaderError {
    InvalidMagic,
    CrcMismatch,
    ContentHashMismatch,
    Bounds,
    Alignment,
    Unsupported,
    InvalidCsr,
    InvalidIndex,
}
impl std::fmt::Display for HeaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            InvalidMagic => "辞書の識別子が正しくありません",
            CrcMismatch => "辞書ヘッダの CRC32 が一致しません",
            ContentHashMismatch => "辞書の内容が破損しています (ContentHashMismatch)",
            Bounds => "辞書のサイズまたは列範囲が不正です",
            Alignment => "辞書のデータ配置が不正です",
            Unsupported => "未対応の辞書形式です",
            InvalidCsr => "辞書の階層索引が不正です",
            InvalidIndex => "辞書の索引または座標が不正です",
        })
    }
}
impl std::error::Error for HeaderError {}
use HeaderError::*;

pub fn seal(data: &mut [u8], mut header: FileHeader) -> Result<(), HeaderError> {
    if data.len() < 64 {
        return Err(Bounds);
    }
    header.magic = MAGIC;
    header.format_major = raw_version(header.profile_flags);
    header.total_file_size = data.len() as u64;
    header.content_xxh3_64 = xxhash_rust::xxh3::xxh3_64(&data[64..]);
    header.header_crc32 = crc32fast::hash(&bytemuck::bytes_of(&header)[..60]);
    data[..64].copy_from_slice(bytemuck::bytes_of(&header));
    Ok(())
}

pub fn inspect(data: &[u8], verified: bool) -> Result<(FileHeader, &[SectionEntry]), HeaderError> {
    let (h, dir) = inspect_prefix(data, data.len() as u64, verified)?;
    if verified && xxhash_rust::xxh3::xxh3_64(&data[64..]) != h.content_xxh3_64 {
        return Err(ContentHashMismatch);
    }
    Ok((h, dir))
}

/// Inspect an aligned header + directory without mapping the payload.
/// The streaming caller must independently verify the content hash.
pub fn inspect_prefix(
    data: &[u8],
    file_size: u64,
    verified: bool,
) -> Result<(FileHeader, &[SectionEntry]), HeaderError> {
    let h: FileHeader = bytemuck::pod_read_unaligned(data.get(..64).ok_or(Bounds)?);
    if h.magic != MAGIC {
        return Err(InvalidMagic);
    }
    if crc32fast::hash(&data[..60]) != h.header_crc32 {
        return Err(CrcMismatch);
    }
    if h.total_file_size != file_size {
        return Err(Bounds);
    }
    if h.format_major != raw_version(h.profile_flags)
        || ProfileFlags::from_bits(h.profile_flags)
            .is_none_or(|f| f.contains(ProfileFlags::CHUNKED))
    {
        return Err(Unsupported);
    }
    let end = 64 + usize::from(h.section_count) * 32;
    if end as u64 > file_size {
        return Err(Bounds);
    }
    let dir: &[SectionEntry] =
        bytemuck::try_cast_slice(data.get(64..end).ok_or(Bounds)?).map_err(|_| Alignment)?;
    if h.format_major == 2 {
        use SectionKind::*;
        let required = [
            Metadata,
            StringPool,
            TrieMuni,
            TrieTownFC,
            ChomeTable,
            MuniTable,
            TownSoA,
            GridL1,
            GridL2,
            BoundaryGeom,
            TownLatIndex,
        ];
        if dir.len() != required.len()
            || !required.iter().all(|k| {
                dir.iter()
                    .any(|e| e.section_id == *k as u16 && e.codec == 0)
            })
        {
            return Err(Unsupported);
        }
    }
    let mut last = end as u64;
    for (i, e) in dir.iter().enumerate() {
        if e.align_pow2 > 12
            || e.offset % (1 << e.align_pow2) != 0
            || (verified && e.offset % 64 != 0)
        {
            return Err(Alignment);
        }
        if e.offset < last || e.offset.checked_add(e.stored_len).ok_or(Bounds)? > h.total_file_size
        {
            return Err(Bounds);
        }
        if e.codec == 0 && e.raw_len != e.stored_len {
            return Err(Bounds);
        }
        if verified && dir[..i].iter().any(|p| p.section_id == e.section_id) {
            return Err(InvalidIndex);
        }
        last = e.offset + e.stored_len;
    }
    Ok((h, dir))
}

pub fn column<T: Pod>(data: &[u8], i: usize) -> Result<&[T], HeaderError> {
    bytemuck::try_cast_slice(column_bytes::<T>(data, i)?).map_err(|_| Alignment)
}
/// Checked byte range for owned decoders without an alignment guarantee.
pub fn column_bytes<T: Pod>(data: &[u8], i: usize) -> Result<&[u8], HeaderError> {
    let h: SubHeader = bytemuck::pod_read_unaligned(data.get(..64).ok_or(Bounds)?);
    let start = *h.offsets.get(i).ok_or(Bounds)? as usize;
    let n = *h.counts.get(i).ok_or(Bounds)? as usize;
    if start < 64 || start % 64 != 0 {
        return Err(Alignment);
    }
    let end = start
        .checked_add(n.checked_mul(size_of::<T>()).ok_or(Bounds)?)
        .ok_or(Bounds)?;
    data.get(start..end).ok_or(Bounds)
}

#[derive(Clone, Copy)]
pub struct Trie<'a, T> {
    pub nodes: &'a [DaNode],
    pub slices: &'a [PostingSlice],
    pub values: &'a [T],
}
impl<'a, T: Pod> Trie<'a, T> {
    pub fn read(data: &'a [u8]) -> Result<Self, HeaderError> {
        Ok(Self {
            nodes: column(data, 0)?,
            slices: column(data, 1)?,
            values: column(data, 2)?,
        })
    }
    pub fn prefixes(&self, mut root: u32, s: &str, mut visit: impl FnMut(usize, u16, &'a [T])) {
        if root == 0 {
            return;
        }
        for (pos, c) in s.bytes().enumerate() {
            if c == 0 {
                return;
            }
            let Some(parent) = self.nodes.get(root as usize) else {
                return;
            };
            let Some(next) = (parent.base as usize).checked_add(c as usize) else {
                return;
            };
            if next == root as usize {
                return;
            }
            let Some(node) = self
                .nodes
                .get(next)
                .filter(|n| n.check == root && n.base > 0)
            else {
                return;
            };
            root = next as u32;
            let Some(leaf) = self
                .nodes
                .get(node.base as usize)
                .filter(|n| n.check == root && n.base < 0)
            else {
                continue;
            };
            let Some(p) = self.slices.get(!leaf.base as usize) else {
                continue;
            };
            let start = p.offset as usize;
            if let Some(v) = self
                .values
                .get(start..start.saturating_add(p.count as usize))
            {
                visit(pos + 1, p.flags, v)
            }
        }
    }
}

pub const ROOT_MARKER: u32 = 0;
pub const PREF_ONLY: u16 = 16;
// TODO: implement guarded 地割 / 甲乙丙丁 parsing with regional fixtures.
pub const HAS_CHIWARI_OR_KANSHI: u8 = 1 << 4;

/// Stage A comparison only. None denotes a removed control or a repeated space.
pub fn comparison_char(c: char, space: bool) -> Option<char> {
    let c = match c {
        '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => char::from_u32(c as u32 - 0xfee0)?,
        ' ' | '　' | '\t' => return (!space).then_some(' '),
        '\u{200b}'..='\u{200f}'
        | '\u{feff}'
        | '\u{2060}'
        | '\u{ad}'
        | '\u{180e}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}'
        | '\u{fe0f}' => return None,
        c if c.is_control() => return None,
        _ => c,
    };
    Some(c.to_ascii_uppercase())
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BoundaryCellHeader {
    pub poly_offset: u32, // BoundaryPolyHeader 配列の開始位置
    pub poly_count: u16,  // このセルに交差する自治体ポリゴン数（通常1〜4）
    pub flags: u16,       // bit0: HAS_COASTAL_MARGIN, bit1: HAS_UNDETERMINED_AREA
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BoundaryPolyHeader {
    pub muni_idx: u16,    // u16::MAX は所属未定地
    pub flags: u16,       // bit0: IS_COASTAL_MARGIN_ONLY
    pub ring_offset: u32, // BoundaryRing 配列の開始位置
    pub ring_count: u16,  // 1=外環のみ、2以上=穴（内環）あり
    pub reserved: u16,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BoundaryRing {
    pub vertex_offset: u32, // VertexI16 配列の開始位置
    pub vertex_count: u16,
    pub is_hole: u8, // 0=外環(CCW), 1=穴(CW)
    pub reserved: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct RevMuniIndex {
    pub root_node: u32, // R-Treeルートノードのインデックス（u32::MAX ならポイント無し）
    pub tree_height: u16, // 木の高さ（通常1〜5）
    pub reserved: u16,
    pub point_offset: u32, // RevPoint 配列の開始位置
    pub point_count: u32,  // 該当自治体のポイント総数
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct FlatRTreeNode {
    pub min_lat_e7: i32,
    pub min_lon_e7: i32,
    pub max_lat_e7: i32,
    pub max_lon_e7: i32,
    pub child_start: u32, // 内部ノードなら子Node配列インデックス、葉ノードならRevPointインデックス
    pub child_count: u16, // 最大16
    pub is_leaf: u8,      // 1=葉（RevPointを指す）, 0=内部ノード
    pub reserved: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct RevPoint {
    pub lat_e7: i32,
    pub lon_e7: i32,
    pub ref_id: u32, // 階層ごとのSoA行インデックス（rsdt_idx / block_idx / town_idx）
    pub level_and_flags: u8, // 下位3bit: MatchLevel, bit3..5: CoordSource, bit6: HAS_COINCIDENT_POINTS
    pub reserved: [u8; 3],
}
pub const LAT_MIN_E7: i32 = 200000000;
pub const LAT_MAX_E7: i32 = 460000000;
pub const LON_MIN_E7: i32 = 1220000000;
pub const LON_MAX_E7: i32 = 1540000000;
pub const L1_STEP_E7: i32 = 500000;
pub const L2_STEP_E7: i32 = 31250;
pub const L1_ROWS: usize = 520;
pub const L1_COLS: usize = 640;
pub const MAX_RTREE_HEIGHT: usize = 8;
pub const TAG_MASK: u32 = 3 << 30;
pub const TAG_SEA: u32 = 0;
pub const TAG_INLAND: u32 = 1 << 30;
pub const TAG_MIXED: u32 = 2 << 30;
pub const CELL_FLAG_MARGIN: u32 = 1 << 29;
pub const MUNI_IDX_UNDETERMINED: u16 = u16::MAX;
pub const IS_COASTAL_MARGIN_ONLY: u16 = 1;
pub const HAS_COINCIDENT_POINTS: u8 = 64;
pub fn priority(p: &RevPoint) -> (u8, u32) {
    (7 - (p.level_and_flags & 7), p.ref_id)
}
#[test]
fn spatial_sizes() {
    assert_eq!((size_of::<VertexI16>(), align_of::<VertexI16>()), (4, 2));
    assert_eq!(
        [
            size_of::<BoundaryCellHeader>(),
            size_of::<BoundaryPolyHeader>(),
            size_of::<BoundaryRing>(),
            size_of::<RevMuniIndex>(),
            size_of::<FlatRTreeNode>(),
            size_of::<RevPoint>()
        ],
        [8, 12, 8, 16, 24, 16]
    );
}

pub fn raw_version(flags: u32) -> u16 {
    if flags & ProfileFlags::COMPACT.bits() != 0 {
        2
    } else {
        1
    }
}
impl ProfileFlags {
    /// Validate the optional section groups before constructing any views.
    /// HAS_REV denotes the grid. Legacy Lite files can include forward
    /// blocks without a reverse point tree.
    pub fn matches_sections(&self, present: impl Fn(SectionKind) -> bool) -> bool {
        use SectionKind::*;
        let block = self.contains(Self::HAS_BLOCK);
        let rsdt = self.contains(Self::HAS_RSDT);
        let rev = self.contains(Self::HAS_REV);
        let compact = self.contains(Self::COMPACT);
        compact == present(TrieTownFC)
            && (!compact
                || (self.bits() == (Self::COMPACT | Self::HAS_REV).bits()
                    && present(TownLatIndex)
                    && !present(TrieTown)))
            && block == present(BlockSoA)
            && rsdt == present(RsdtSoA)
            && (!rsdt || block)
            && block == present(CoordOverflow)
            && [GridL1, GridL2, BoundaryGeom]
                .into_iter()
                .all(|k| present(k) == rev)
            && (!present(RevPoints) || rev && block)
            && (!present(TownLatIndex) || rev && !block && !present(RevPoints))
    }
}
