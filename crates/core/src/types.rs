use bitflags::bitflags;
/// ジオコーディングのトップレベル結果（入力文字列のライフタイム 'inp を借用）
#[derive(Debug, Clone)]
pub struct GeocodeResult<'inp> {
    pub status: GeocodeStatus<'inp>,
    pub warnings: WarningFlags,
    /// 元入力（正規化前）の UTF-8 バイト長（監査用）
    pub input_byte_len: u32,
}
#[derive(Debug, Clone)]
// Inline results keep the ambiguous path allocation-free too.
#[allow(clippy::large_enum_variant)]
pub enum GeocodeStatus<'inp> {
    /// 一意に解決（ただし到達階層は match_level で明示）
    Resolved(ResolvedAddress<'inp>),
    /// 複数候補が競合し、決定論的に1件へ絞れない（勝手に選ばない）
    Ambiguous(AmbiguousDetail<'inp>),
    /// 自治体レベル以前で解決不能
    Unresolved(UnresolvedReason),
}
#[derive(Debug, Clone)]
pub struct ResolvedAddress<'inp> {
    pub match_level: MatchLevel,
    pub address_system: AddressSystem,
    // --- 辞書ID（正規表記文字列は StringPool から O(1) ゼロコピー取得） ---
    pub pref_code: u8, // 1..=47
    pub lg_code: u32,  // 6桁全国地方公共団体コード
    pub muni_idx: u16,
    pub town_idx: Option<u32>,
    pub machiaza_id: Option<MachiazaId>,
    // --- 数値階層（未到達なら None） ---
    pub block_num: Option<u32>,
    pub block_sub: Option<u16>,
    pub rsdt_num: Option<u32>,
    pub rsdt_sub: Option<u16>,
    // --- 座標と出所（1e-7度固定小数点） ---
    pub coord: Option<CoordE7>,
    pub coord_source: CoordSource,
    // --- 情報欠落ゼロのための元入力スライス ---
    /// 一致した範囲の元文字列
    pub matched_raw: &'inp str,
    /// 未解析の残余文字列（建物名・部屋番号・未登録番地等を無加工で保持）
    pub residual: &'inp str,
    /// 京都市の通り名など、町字前に分離された修飾表記
    pub street_prefix: Option<&'inp str>,
}
#[derive(Debug, Clone)]
pub struct AmbiguousDetail<'inp> {
    pub reason: AmbiguityReason,
    /// 競合した候補一覧（最大件数で上限キャップし爆発防止）
    pub candidates:
        arrayvec::ArrayVec<AmbiguousCandidate<'inp>, { crate::MAX_AMBIGUOUS_CANDIDATES }>,
    pub total_candidate_count: u16,
    /// 元入力
    pub raw_input: &'inp str,
}
#[derive(Debug, Clone)]
pub struct AmbiguousCandidate<'inp> {
    pub resolved: ResolvedAddress<'inp>,
    pub warnings: WarningFlags,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum MatchLevel {
    Prefecture = 1,
    Municipality = 2,
    Town = 3,  // 大字・町丁目（ABR町字ID確定）
    Block = 4, // 街区符号または地番まで確定（いずれも枝番は block_sub）
    Rsdt = 5,  // 住居表示の住居番号（rsdt_num）まで確定
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AddressSystem {
    Unknown = 0,
    JukyoHyoji = 1, // 住居表示実施区域
    Chiban = 2,     // 地番区域
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CoordSource {
    None = 0,
    AbrRsdt = 1,
    AbrBlock = 2,
    AbrTown = 3,
    IsjSupplement = 4, // 位置参照情報による欠損補完
    ParcelCentroid = 5,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(transparent)]
pub struct MachiazaId(pub u32);
impl core::fmt::Display for MachiazaId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:07}", self.0)
    }
}
pub use jgeocode_format::CoordE7;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbiguityReason {
    /// 県名省略等で複数自治体が残り、町字でも一意化できなかった
    MultipleMunicipalities,
    /// 同一自治体内で複数町字（例：大字と丁目省略形）が競合した
    MultipleTowns,
    /// 異体字・省略エイリアスが複数の実在地名に衝突した
    AliasCollision,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnresolvedReason {
    InvalidDictionary,
    EmptyInput,
    NoMunicipalityMatch,
    NonJapaneseOrCorrupted,
}
bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct WarningFlags: u32 {
        const NONE                       = 0;
        const MUNI_NOT_FOUND=1<<14;
const PREF_INFERRED              = 1 << 0;  // 県名省略キー経由で照合
        const GUN_OMITTED                = 1 << 1;  // 郡名省略を補完
        const OAZA_OMITTED               = 1 << 2;  // 大字・字省略を補完
        const ALIAS_MATCHED              = 1 << 3;  // 異体字・旧表記エイリアス経由
        const CHOME_IMPLICIT_PARSED      = 1 << 4;  // 「西新宿2-8」の2を丁目として解決
        const KYOTO_STREET_EXTRACTED     = 1 << 5;  // 京都市通り名を分離保持
        const BLOCK_NOT_FOUND            = 1 << 6;  // 数値トークンあり・辞書に街区/地番なし
        const RSDT_NOT_FOUND             = 1 << 7;  // 街区一致・辞書に号なし
        const COORD_SUPPLEMENTED         = 1 << 8;  // ABR欠損のためISJ等で補完
        const COORD_MISSING              = 1 << 9;  // 該当階層に座標なし
        const TRAILING_NUMERIC_RESIDUAL  = 1 << 10; // 号の後ろに部屋番号等の数値残余あり
        const SUSPICIOUS_BOUNDARY        = 1 << 11; // 町字末尾の区切りが不自然
        const INVISIBLE_CHAR_STRIPPED    = 1 << 12; // 制御文字・不可視文字を除去
        const WARD_INFERRED              = 1 << 13; // 政令市区名省略を補完
        const BLOCK_INTERPRETATION_CONFLICT = 1 << 15; // 枝付き街区にも一致し、通常の住居番号を優先
        const SCAN_TRUNCATED             = 1 << 16; // 原文の走査上限を超えたため末尾は未検査
    }
}
pub struct FallbackPolicy {
    /// この階層未満ならフォールバック対象（例: MatchLevel::Block や Rsdt）
    pub min_level: MatchLevel,
    /// 境界不審・番地未登録をフォールバック対象にするか
    pub fallback_on_missing_number: bool,
    pub fallback_on_suspicious_boundary: bool,
}
impl GeocodeResult<'_> {
    pub fn needs_external_fallback(&self, policy: &FallbackPolicy) -> bool {
        match &self.status {
            GeocodeStatus::Unresolved(_) | GeocodeStatus::Ambiguous(_) => true,
            GeocodeStatus::Resolved(r) => {
                if r.match_level < policy.min_level {
                    return true;
                }
                if policy.fallback_on_missing_number
                    && self
                        .warnings
                        .intersects(WarningFlags::BLOCK_NOT_FOUND | WarningFlags::RSDT_NOT_FOUND)
                {
                    return true;
                }
                if policy.fallback_on_suspicious_boundary
                    && self.warnings.contains(WarningFlags::SUSPICIOUS_BOUNDARY)
                {
                    return true;
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ReverseOptions {
    /// ポイント最近傍探索の許容半径（メートル）。超えた場合は安全停止。
    pub max_distance_m: f32,
    /// 海岸線マージン（約25m）内の座標を陸地として受理するか（falseなら厳密陸地のみ）
    pub allow_coastal_margin: bool,
    /// Lite辞書やポイント欠損時に自治体確定のみで返すことを許容するか
    pub allow_municipality_only: bool,
}
impl Default for ReverseOptions {
    fn default() -> Self {
        Self {
            max_distance_m: 500.0,
            allow_coastal_margin: true,
            allow_municipality_only: true,
        }
    }
}
#[derive(Debug, Clone)]
pub struct ReverseResult {
    pub status: ReverseStatus,
    pub warnings: ReverseWarningFlags,
}
#[derive(Debug, Clone)]
pub enum ReverseStatus {
    /// 自治体以上を確定
    Resolved(ReverseMatch),
    /// 自治体は確定したが許容半径内に詳細点が存在せず、allow_municipality_only が false
    OutOfRadius {
        pref_code: u8,
        lg_code: u32,
        muni_idx: u16,
    },
    /// 海上・国外・日本の有効範囲外（誤吸着せず明示拒否）
    SeaOrOutside,
    /// 所属未定地（境界未定地域）に該当
    UndeterminedArea,
    /// 辞書に逆引きセクション非搭載
    Unsupported,
    /// reverse feature 無効ビルド
    FeatureDisabled,
    /// NaN / Inf / 範囲異常の入力
    InvalidInput,
}
#[derive(Debug, Clone)]
pub struct ReverseMatch {
    pub match_level: MatchLevel, // Municipality / Town / Block / Rsdt
    pub pref_code: u8,
    pub lg_code: u32,
    pub muni_idx: u16,
    pub town_idx: Option<u32>,
    pub machiaza_id: Option<MachiazaId>,
    pub block_num: Option<u32>,
    pub block_sub: Option<u16>,
    pub rsdt_num: Option<u32>,
    pub rsdt_sub: Option<u16>,
    /// ヒットした辞書ポイントの座標と出所（自治体のみ確定時は None）
    pub matched_coord: Option<CoordE7>,
    pub coord_source: CoordSource,
    /// クエリ座標からヒットポイントまでの実測距離（メートル）。自治体のみ時は None
    pub distance_m: Option<f32>,
}
bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct ReverseWarningFlags: u32 {
        const NONE                       = 0;
        const COASTAL_MARGIN_HIT         = 1 << 0; // 海岸線マージン（海側25m等）により自治体確定
        const BOUNDARY_POLYGON_EVALUATED = 1 << 1; // L2境界セルで厳密ポリゴン判定を経由
        const NO_POINT_WITHIN_RADIUS     = 1 << 2; // 自治体は確定したが許容半径内に詳細点なし
        const COINCIDENT_POINTS_EXIST    = 1 << 3; // 同一座標に複数の号・街区が重なっている
        const LITE_PROFILE_TOWN_ONLY     = 1 << 4; // Lite辞書のため町字レベルまでの逆引き
        const COORD_SUPPLEMENTED         = 1 << 5; // ヒットした点がISJ補完由来
    }
}
pub struct ReverseFallbackPolicy {
    pub min_level: MatchLevel,
    pub max_acceptable_distance_m: f32,
    pub fallback_on_coastal_margin: bool,
}
impl ReverseResult {
    pub fn needs_external_fallback(&self, policy: &ReverseFallbackPolicy) -> bool {
        match &self.status {
            ReverseStatus::SeaOrOutside | ReverseStatus::InvalidInput => false,
            ReverseStatus::UndeterminedArea | ReverseStatus::OutOfRadius { .. } => true,
            ReverseStatus::Unsupported | ReverseStatus::FeatureDisabled => true,
            ReverseStatus::Resolved(m) => {
                if m.match_level < policy.min_level {
                    return true;
                }
                if let Some(d) = m.distance_m {
                    if d > policy.max_acceptable_distance_m {
                        return true;
                    }
                } else {
                    return true;
                }
                if policy.fallback_on_coastal_margin
                    && self
                        .warnings
                        .contains(ReverseWarningFlags::COASTAL_MARGIN_HIT)
                {
                    return true;
                }
                false
            }
        }
    }
}
