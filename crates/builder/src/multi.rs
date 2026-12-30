use super::*;
use serde::Serialize;
use std::{
    collections::{BTreeSet, btree_map::Entry},
    io::{BufReader, BufWriter, Write},
    path::PathBuf,
};

// Hash the exact source stream before decoding (including BOM and line endings).
struct Hashed<'a>(fs::File, &'a mut Sha256);
impl std::io::Read for Hashed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}
pub trait SpatialValidator {
    fn contains(&self, lg_code: u32, lat: f64, lon: f64) -> bool;
}
#[derive(Default, Serialize)]
pub(super) struct Stats {
    pub abr_outside_muni_town: u64,
    pub abr_outside_muni_block: u64,
    pub abr_outside_muni_parcel: u64,
    pub abr_outside_muni_rsdt: u64,
    isj_supplements_no_abr_ref: u64,
    isj_supplements_town_rep_only: u64,
    isj_supplements_rep_fallback: u64,
    #[serde(skip)]
    pub outside: BTreeMap<(u32, u32), u64>,
    omitted_parcel_ids: u64,
    omitted_parcel_rows: u64,
    ambiguous_position_ids: u64,
    dual_system_towns: u64,
    merged_same_coord: u64,
    merged_different_coord: u64,
    merged_missing_coord: u64,
    rsdt_primary_overflow: u64,
    rsdt_sub_overflow: u64,
    abolished: u64,
    future: u64,
    parent_cities: u64,
    excluded_children: u64,
    system_mismatch: u64,
    isj_unmatched: u64,
    isj_collisions: u64,
    isj_existing: u64,
    isj_deleted: u64,
    unsupported_numbers: u64,
    pub quarantine_reasons: BTreeMap<&'static str, u64>,
    non_numeric_parcels: u64,
    unsupported_parcels: u64,
    max_primary: u64,
    max_branch: u64,
    primary_over_65535: u64,
    branch_over_1023: u64,
    zero_machiaza: u64,
    kyoto_duplicate_towns: u64,
    iwate_chiwari: u64,
    kou_otsu: u64,
    max_expansion: usize,
    expansion_over_limit: u64,
}
// Masters iterate in ascending source ID order. Only a missing point can be replaced.
fn merge<K: Ord>(
    map: &mut BTreeMap<K, (bool, Option<Point>)>,
    key: K,
    p: Option<Point>,
    stats: &mut Stats,
) {
    match map.entry(key) {
        Entry::Vacant(v) => {
            v.insert((false, p));
        }
        Entry::Occupied(mut v) => {
            let (same, chosen) = v.get_mut();
            match (*chosen, p) {
                (Some(a), Some(b)) if a == b => {
                    *same = true;
                    stats.merged_same_coord += 1
                }
                (Some(_), Some(_)) => stats.merged_different_coord += 1,
                _ => {
                    stats.merged_missing_coord += 1;
                    if chosen.is_none() {
                        *chosen = p
                    }
                }
            }
        }
    }
}
impl Stats {
    pub fn town(&mut self, r: &Row, count: usize) {
        self.zero_machiaza += u64::from(r.machiaza_id == 0);
        self.iwate_chiwari += u64::from(r.pref == "岩手県" && r.town.contains("地割"));
        self.kou_otsu +=
            u64::from(r.town.contains(['甲', '乙', '丙', '丁']) && !r.town.ends_with("丁目"));
        self.max_expansion = self.max_expansion.max(count);
        self.expansion_over_limit += u64::from(count > 16);
    }
    pub fn number(&mut self, n: u64, b: u64) {
        self.max_primary = self.max_primary.max(n);
        self.max_branch = self.max_branch.max(b);
        self.primary_over_65535 += u64::from(n > 65535);
        self.branch_over_1023 += u64::from(b > 1023);
    }
    pub fn kyoto(&mut self, count: usize) {
        self.kyoto_duplicate_towns += count as u64;
    }
}
#[derive(Deserialize)]
struct Source {
    kind: String,
    file: PathBuf,
    url: String,
    snapshot: u32,
    #[serde(default)]
    encoding: String,
    sha256: String,
}
fn date(s: &str) -> Result<u32> {
    let s = s.replace(['-', '/'], "");
    let d = s.parse::<u32>()?;
    let y = d / 10000;
    let last = match d / 100 % 100 {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    if s.len() != 8 || y < 1000 || !(1..=last).contains(&(d % 100)) {
        return Err(format!("invalid date {s}").into());
    }
    Ok(d)
}
fn code(s: &str) -> Result<u32> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid lg_code".into());
    }
    let n = s.parse::<u32>()?;
    match s.len() {
        5 => (0..10).map(|i| 10 * n + i).find(|&x| validate_lg_code(x)),
        6 if validate_lg_code(n) => Some(n),
        _ => None,
    }
    .ok_or_else(|| format!("invalid lg_code {s}").into())
}
fn url(s: &str) -> bool {
    s.strip_prefix("https://")
        .and_then(|v| v.split('/').next())
        .is_some_and(|h| {
            h.contains('.')
                && h.split('.').all(|p| {
                    !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
        })
        && !s.chars().any(char::is_whitespace)
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Debug)]
struct City {
    pref: String,
    county: String,
    city: String,
    ward: String,
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Debug, PartialOrd, Ord)]
enum Id {
    Town(u32),
    Block(u32, String),
    Parcel(u32, String),
    House(u32, String, String, String),
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
enum Attr {
    Town(String, String, String, bool),
    Number(String, String, String),
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
struct Origin {
    file: usize,
    line: u64,
}
type Number = (u32, u16);
type Point = (i32, i32);

// Even populations use the midpoint rounded toward zero in E7 units.
// Widen before adding two longitudes, which may overflow i32.
fn median_e7(mut values: Vec<i32>) -> i32 {
    values.sort_unstable();
    let n = values.len();
    ((i64::from(values[(n - 1) / 2]) + i64::from(values[n / 2])) / 2) as i32
}

type IsjCandidate = (Origin, String, String);
type IsjKey = (String, Option<Number>, Option<bool>);
#[derive(Serialize, Deserialize, Debug)]
enum Record {
    Master(Id, Attr),
    Position(Id, String, String),
    Isj(IsjKey, String, String),
}
#[derive(Default)]
struct Table {
    masters: BTreeMap<Id, (Origin, Attr)>,
    positions: BTreeMap<Id, (Origin, Option<Point>)>,
    isj: BTreeMap<IsjKey, Vec<IsjCandidate>>,
}
pub(super) struct Scratch(pub PathBuf);
impl Scratch {
    pub(super) fn create() -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        loop {
            let path = std::env::temp_dir().join(format!(
                "jgeocode-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}
#[test]
fn parallel_scratch() {
    let dirs: Vec<_> = (0..96)
        .map(|_| std::thread::spawn(|| Scratch::create().unwrap()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    let paths: BTreeSet<_> = dirs.iter().map(|d| d.0.clone()).collect();
    assert_eq!(paths.len(), 96);
    drop(dirs);
    assert!(paths.iter().all(|p| !p.exists()))
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub(super) struct Input<'a> {
    omit_conflicting_parcel_ids: bool,
    omit_ambiguous_positions: bool,
    prefer_residential: bool,
    sources: Vec<Source>,
    cities: BTreeMap<u32, (Origin, City)>,
    tmp: Scratch,
    pub stats: Stats,
    pub quarantine: Vec<Value>,
    pub(super) grid: Option<spatial::Lookup>,
    pub(super) validator: Option<&'a dyn SpatialValidator>,
    quarantine_outside: bool,
    outside: BTreeSet<Point>,
    pub log: Option<&'a mut dyn Write>,
    margin: f64,
}
fn chome(s: &str) -> Option<u16> {
    let raw = s.strip_suffix("丁目")?;
    raw.parse::<u16>()
        .ok()
        .filter(|n| (1..=9999).contains(n))
        .or_else(|| (1..=99).find(|&n| kanji(n) == raw))
}
fn stripped(s: &str) -> &str {
    s.strip_prefix("大字")
        .or_else(|| s.strip_prefix('字'))
        .unwrap_or(s)
}
fn abr_key(stem: &str, c: &str, k: &str) -> String {
    if c.is_empty() && k.is_empty() && matches!(stem, "大字" | "字") {
        return stem.to_owned();
    }
    let c = key_of(c);
    let suffix = chome(&c).map_or(c, |n| format!("{n}丁目"));
    format!("{}{}{}", stripped(&key_of(stem)), suffix, key_of(k))
}
fn strict(s: &str) -> String {
    let normalized = key_of(s);
    if matches!(normalized.as_str(), "大字" | "字") {
        return normalized;
    }
    let k = stripped(&normalized);
    if let Some(prefix) = k.strip_suffix("丁目") {
        let stem = prefix.trim_end_matches(|c: char| c.is_ascii_digit());
        if stem.len() < prefix.len() {
            return abr_key(stem, &k[stem.len()..], "");
        }
        let stem = prefix.trim_end_matches(|c: char| "一二三四五六七八九十百千".contains(c));
        if !stem.ends_with('第') && !stem.is_empty() {
            return abr_key(stem, &k[stem.len()..], "");
        }
    }
    k.into()
}
fn system(s: &str) -> Result<bool> {
    match s {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(format!("invalid address flag {s}").into()),
    }
}
fn required(s: &str) -> Result<String> {
    if s.is_empty() {
        Err("missing ID".into())
    } else {
        Ok(s.into())
    }
}
fn num(s: &str) -> Option<Number> {
    let k = key_of(s);
    let (a, b) = k.split_once('-').unwrap_or((&k, "0"));
    Some((a.parse().ok()?, b.parse().ok()?))
}
fn required_columns(kind: &str) -> Result<Vec<&'static str>> {
    let base = kind.strip_suffix("_pos").unwrap_or(kind);
    let pos = base != kind;
    let mut fields = match base {
        "mt_city" if !pos => vec!["lg_code", "pref", "city", "ward"],
        "mt_town" => vec!["lg_code", "machiaza_id"],
        "mt_rsdtdsp_blk" => vec!["lg_code", "machiaza_id", "blk_id"],
        "mt_rsdtdsp_rsdt" => vec!["lg_code", "machiaza_id", "blk_id", "rsdt_id"],
        "mt_parcel" => vec!["lg_code", "machiaza_id", "prc_id"],
        "isj_town" if !pos => vec!["市区町村コード", "大字町丁目名", "緯度", "経度"],
        "isj_block" if !pos => vec![
            "都道府県名",
            "市区町村名",
            "大字・町丁目名",
            "街区符号・地番",
            "緯度",
            "経度",
            "住居表示フラグ",
        ],
        _ => return Err(format!("unknown kind {kind}").into()),
    };
    if pos {
        fields.extend(["rep_lat", "rep_lon"])
    } else {
        match base {
            "mt_town" => fields.extend(["oaza_cho", "chome", "koaza", "rsdt_addr_flg"]),
            "mt_rsdtdsp_blk" => fields.push("blk_num"),
            "mt_rsdtdsp_rsdt" => fields.push("rsdt_num"),
            "mt_parcel" => fields.push("prc_num1"),
            _ => (),
        }
    }

    Ok(fields)
}
fn abr_record<'r>(
    base: &str,
    pos: bool,
    city: &City,
    o: Origin,
    f: impl Fn(&str) -> &'r str,
) -> Result<Record> {
    let raw = f("machiaza_id");
    if raw.len() != 7 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(format!("invalid machiaza_id {raw}").into());
    }
    let t = raw.parse()?;
    let id = match base {
        "mt_town" => Id::Town(t),
        "mt_rsdtdsp_blk" => Id::Block(t, required(f("blk_id"))?),
        "mt_rsdtdsp_rsdt" => Id::House(
            t,
            required(f("blk_id"))?,
            required(f("rsdt_id"))?,
            f("rsdt2_id").into(),
        ),
        _ => Id::Parcel(t, required(f("prc_id"))?),
    };
    Ok(if pos {
        Record::Position(id, f("rep_lat").into(), f("rep_lon").into())
    } else {
        let attr = match base {
            "mt_town" => {
                if [
                    ("pref", &city.pref),
                    ("city", &city.city),
                    ("county", &city.county),
                    ("ward", &city.ward),
                ]
                .iter()
                .any(|(k, v)| !f(k).is_empty() && f(k) != **v)
                {
                    return Err(format!("conflicting city at {o:?}").into());
                }
                Attr::Town(
                    f("oaza_cho").into(),
                    f("chome").into(),
                    f("koaza").into(),
                    system(f("rsdt_addr_flg"))?,
                )
            }
            "mt_rsdtdsp_blk" => Attr::Number(f("blk_num").into(), String::new(), String::new()),
            "mt_rsdtdsp_rsdt" => {
                Attr::Number(f("rsdt_num").into(), f("rsdt_num2").into(), String::new())
            }
            _ => Attr::Number(
                f("prc_num1").into(),
                f("prc_num2").into(),
                f("prc_num3").into(),
            ),
        };
        Record::Master(id, attr)
    })
}
impl<'a> Input<'a> {
    pub fn new(
        dir: &Path,
        source: &Value,
        snapshot: u32,
        validator: Option<&'a dyn SpatialValidator>,
    ) -> Result<Self> {
        let mut sources: Vec<Source> = serde_json::from_value(source["files"].clone())?;
        date(&snapshot.to_string())?;
        if !url(source["url"].as_str().unwrap_or(""))
            || !sources.iter().any(|s| s.kind == "mt_town")
            || !sources.iter().any(|s| s.kind == "mt_city")
        {
            return Err("missing URL, mt_city or mt_town".into());
        }
        sources.sort_by_key(|s| s.kind != "mt_city");
        let margin = match source.get("margin_km") {
            None => 5.,
            Some(x) => x.as_f64().filter(|x| *x >= 0.).ok_or("invalid margin_km")?,
        };

        let mut this = Self {
            omit_conflicting_parcel_ids: source
                .get("omit_conflicting_parcel_ids")
                .map(|v| v.as_bool().ok_or("invalid omit_conflicting_parcel_ids"))
                .transpose()?
                .unwrap_or(false),
            prefer_residential: source
                .get("prefer_residential")
                .map(|v| v.as_bool().ok_or("invalid prefer_residential"))
                .transpose()?
                .unwrap_or(false),
            omit_ambiguous_positions: source
                .get("omit_ambiguous_positions")
                .map(|v| v.as_bool().ok_or("invalid omit_ambiguous_positions"))
                .transpose()?
                .unwrap_or(false),
            sources,
            cities: BTreeMap::new(),
            tmp: Scratch::create()?,
            stats: Stats::default(),
            quarantine: vec![],
            outside: BTreeSet::new(),
            log: None,
            quarantine_outside: source
                .get("quarantine_outside_abr_coords")
                .map(|v| v.as_bool().ok_or("invalid quarantine_outside_abr_coords"))
                .transpose()?
                .unwrap_or(false),
            grid: None,
            validator,
            margin,
        };
        let mut files = BTreeSet::new();
        let mut names = BTreeMap::<String, BTreeSet<u32>>::new();
        let mut parents = BTreeMap::<String, BTreeSet<String>>::new();
        // Bound simultaneously open partition files. Process all city masters first.
        let mut writers = BTreeMap::new();
        for (i, src) in this.sources.iter().enumerate() {
            let path = dir.join(&src.file);
            if !url(&src.url)
                || date(&src.snapshot.to_string())? > snapshot
                || (!src.kind.starts_with("isj_") && src.snapshot != snapshot)
                || src
                    .file
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
                || path
                    .extension()
                    .is_none_or(|s| !s.eq_ignore_ascii_case("csv"))
                || !path.canonicalize()?.starts_with(dir.canonicalize()?)
                || !files.insert(path.canonicalize()?)
            {
                return Err(format!("invalid source {:?}", src.file).into());
            }
            let mut hash = Sha256::new();
            let raw = Hashed(fs::File::open(&path)?, &mut hash);
            let encoding = match src.encoding.to_ascii_lowercase().as_str() {
                "" | "utf-8" => encoding_rs::UTF_8,
                "shift_jis" | "cp932" => encoding_rs::SHIFT_JIS,
                _ => return Err("unknown encoding".into()),
            };
            let decoded = encoding_rs_io::DecodeReaderBytesBuilder::new()
                .encoding(Some(encoding))
                .build(raw);
            let mut reader = csv::Reader::from_reader(decoded);
            let h = reader.headers()?.clone();
            let kind = src.kind.as_str();
            let base = kind.strip_suffix("_pos").unwrap_or(kind);
            let pos = base != kind;
            let fields = required_columns(kind)?;
            let index: BTreeMap<_, _> = h
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    // ISJ 24.0a omits 町. Canonicalize before checking duplicates
                    // so two competing columns cannot silently shadow each other.
                    let k = match (kind, k.trim_start_matches('\u{feff}')) {
                        ("isj_block", "大字・丁目名") => "大字・町丁目名",
                        (_, k) => k,
                    };
                    (k, i)
                })
                .collect();
            if index.len() != h.len() || fields.iter().any(|k| !index.contains_key(k)) {
                return Err(format!("invalid headers {:?}, expected {fields:?}", src.file).into());
            }
            for row in reader.records() {
                let row = row?;
                let o = Origin {
                    file: i,
                    line: row.position().ok_or("line")?.line(),
                };
                if row.as_slice().contains('\u{fffd}') {
                    return Err(format!("decoding error {:?}:{}", src.file, o.line).into());
                }
                let f = |k: &str| index.get(k).and_then(|&j| row.get(j)).unwrap_or("").trim();
                if kind == "isj_block"
                    && [f("更新前履歴フラグ"), f("更新後履歴フラグ")].contains(&"3")
                {
                    this.stats.isj_deleted += 1;
                    continue;
                }
                let lg = if kind == "isj_block" && f("市区町村コード").is_empty() {
                    let name = key_of(&format!("{}{}", f("都道府県名"), f("市区町村名")));
                    match names.get(&name) {
                        Some(set) if set.len() == 1 => *set.first().unwrap(),
                        Some(_) => {
                            this.stats.isj_collisions += 1;
                            continue;
                        }
                        None => {
                            this.stats.isj_unmatched += 1;
                            continue;
                        }
                    }
                } else {
                    code(if kind.starts_with("isj_") {
                        f("市区町村コード")
                    } else {
                        f("lg_code")
                    })?
                };
                if !validate_lg_code(lg) {
                    return Err("invalid lg_code".into());
                }
                if !f("ablt_date").is_empty() && date(f("ablt_date"))? <= snapshot {
                    this.stats.abolished += 1;
                    continue;
                }
                if !f("efct_date").is_empty() && date(f("efct_date"))? > snapshot {
                    this.stats.future += 1;
                    continue;
                }
                if kind == "mt_city" {
                    let city = City {
                        pref: required(f("pref"))?,
                        county: f("county").into(),
                        city: required(f("city"))?,
                        ward: f("ward").into(),
                    };
                    if !city.ward.is_empty() {
                        parents
                            .entry(city.pref.clone())
                            .or_default()
                            .insert(city.city.clone());
                    }
                    for county in ["", &city.county] {
                        names
                            .entry(key_of(&format!(
                                "{}{county}{}{}",
                                city.pref, city.city, city.ward
                            )))
                            .or_default()
                            .insert(lg);
                    }
                    if let Some((prev, old)) = this.cities.insert(lg, (o, city.clone())) {
                        if old != city {
                            return Err(this.conflict(prev, o));
                        }
                    }
                    continue;
                }
                let Some((_, city)) = this.cities.get(&lg).filter(|(_, c)| {
                    !c.ward.is_empty()
                        || !parents
                            .get(&c.pref)
                            .is_some_and(|names| names.contains(&c.city))
                }) else {
                    if kind.starts_with("isj_") {
                        this.stats.isj_unmatched += 1
                    } else {
                        this.stats.excluded_children += 1
                    }
                    continue;
                };
                let record = if kind.starts_with("isj_") {
                    let key = if kind == "isj_town" {
                        (strict(f("大字町丁目名")), None, None)
                    } else {
                        let Some(n) = num(f("街区符号・地番")) else {
                            this.stats.isj_unmatched += 1;
                            continue;
                        };
                        // 代表フラグ is a convenience marker, not proof of uniqueness.
                        // Retain all live rows for the collision check.
                        let name = format!("{}{}", f("大字・町丁目名"), f("小字・通称名"));
                        (strict(&name), Some(n), Some(system(f("住居表示フラグ"))?))
                    };
                    Record::Isj(key, f("緯度").into(), f("経度").into())
                } else {
                    abr_record(base, pos, city, o, f)?
                };
                if writers.len() >= 128 && !writers.contains_key(&lg) {
                    for w in writers.values_mut() {
                        Write::flush(w)?
                    }
                    writers.clear()
                }
                let w = match writers.entry(lg) {
                    Entry::Occupied(v) => v.into_mut(),
                    Entry::Vacant(v) => v.insert(BufWriter::new(
                        fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(this.tmp.0.join(lg.to_string()))?,
                    )),
                };
                serde_json::to_writer(&mut *w, &(o, record))?;
                w.write_all(b"\n")?;
            }
            drop(reader);
            if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&src.sha256) {
                return Err(format!("SHA-256 mismatch {:?}", src.file).into());
            }
        }
        for w in writers.values_mut() {
            w.flush()?
        }
        this.cities.retain(|_, (_, c)| {
            let parent = c.ward.is_empty()
                && parents
                    .get(&c.pref)
                    .is_some_and(|names| names.contains(&c.city));
            this.stats.parent_cities += u64::from(parent);
            !parent
        });
        Ok(this)
    }
    fn conflict(&self, a: Origin, b: Origin) -> Box<dyn std::error::Error> {
        format!(
            "conflicting ID {:?} line {} and {:?} line {}",
            self.sources[a.file].file, a.line, self.sources[b.file].file, b.line
        )
        .into()
    }
    pub fn codes(&self) -> Vec<u32> {
        self.cities.keys().copied().collect()
    }

    fn reject(
        &mut self,
        lg: u32,
        o: Origin,
        a: &str,
        b: &str,
        reason: &'static str,
    ) -> Result<Option<Point>> {
        *self.stats.quarantine_reasons.entry(reason).or_default() += 1;
        let src = &self.sources[o.file];
        let row = json!({"kind":src.kind,"file":src.file,"line":o.line,"lg_code":format!("{lg:06}"),"lat":a,"lon":b,"reason":reason});
        if let Some(w) = self.log.as_mut() {
            writeln!(w, "{row}")?
        } else {
            self.quarantine.push(row)
        }
        Ok(None)
    }
    fn point(
        &mut self,
        lg: u32,
        o: Origin,
        a: &str,
        b: &str,
        id: Option<&Id>,
    ) -> Result<Option<Point>> {
        if a.is_empty() || b.is_empty() {
            return Ok(None);
        }
        let (y, x) = (a.parse::<f64>()?, b.parse::<f64>()?);
        if !y.is_finite() || !x.is_finite() || (x == 0. && y == 0.) {
            return Ok(None);
        }
        let lat = 20.0..=46.0;
        let lon = 122.0..=154.0;
        if lat.contains(&x) && lon.contains(&y) {
            return self.reject(lg, o, a, b, "swapped");
        }
        if !lat.contains(&y) || !lon.contains(&x) {
            return self.reject(lg, o, a, b, "bbox");
        }
        let point = ((y * 1e7).round() as i32, (x * 1e7).round() as i32);
        let inside = match (&self.validator, &mut self.grid) {
            (Some(v), _) => v.contains(lg, y, x),
            (_, Some(g)) => g.contains(lg, y, x)?,
            _ => true,
        };
        if !inside {
            let Some(id) = id else {
                return self.reject(lg, o, a, b, "polygon");
            };
            let (town, n) = match id {
                Id::Town(t) => (t, &mut self.stats.abr_outside_muni_town),
                Id::Block(t, ..) => (t, &mut self.stats.abr_outside_muni_block),
                Id::Parcel(t, ..) => (t, &mut self.stats.abr_outside_muni_parcel),
                Id::House(t, ..) => (t, &mut self.stats.abr_outside_muni_rsdt),
            };
            *n += 1;
            *self.stats.outside.entry((lg, *town)).or_default() += 1;
            self.outside.insert(point);
            // Compare original positions for H-05 before dropping quarantined coordinates.
            if self.quarantine_outside {
                self.reject(lg, o, a, b, "abr_polygon")?;
            }
        }
        Ok(Some(point))
    }
    fn read(&mut self, lg: u32) -> Result<Table> {
        let mut t = Table::default();
        let mut ambiguous = BTreeSet::new();
        let mut parcel_counts = BTreeMap::new();
        let mut rejected = BTreeSet::new();
        let mut dual = BTreeSet::new();
        let path = self.tmp.0.join(lg.to_string());
        if !path.try_exists()? {
            return Ok(t);
        }
        let stream = serde_json::Deserializer::from_reader(BufReader::new(fs::File::open(path)?))
            .into_iter::<(Origin, Record)>();
        for row in stream {
            let (o, r) = row?;
            match r {
                Record::Master(id, attr) => {
                    if self.omit_conflicting_parcel_ids && matches!(id, Id::Parcel(..)) {
                        *parcel_counts.entry(id.clone()).or_insert(0u64) += 1;
                    }
                    match t.masters.entry(id) {
                        Entry::Vacant(v) => {
                            v.insert((o, attr));
                        }
                        Entry::Occupied(mut v) => {
                            // ABR can list both systems under a single town ID. The current
                            // dictionary has just one system bit. Only project on explicit request.
                            if self.prefer_residential {
                                if let (Attr::Town(a, b, c, x), Attr::Town(d, e, f, y)) =
                                    (&v.get().1, &attr)
                                {
                                    if (a, b, c) == (d, e, f) && x != y {
                                        if dual.insert(v.key().clone()) {
                                            self.stats.dual_system_towns += 1;
                                        }
                                        if *y {
                                            v.insert((o, attr));
                                        }
                                        continue;
                                    }
                                }
                            }
                            if v.get().1 != attr {
                                if self.omit_conflicting_parcel_ids
                                    && matches!(v.key(), Id::Parcel(..))
                                {
                                    rejected.insert(v.key().clone());
                                    continue;
                                }
                                return Err(self.conflict(v.get().0, o));
                            }
                        }
                    }
                }
                Record::Position(id, a, b) => {
                    let p = self.point(lg, o, &a, &b, Some(&id))?;
                    if ambiguous.contains(&id) {
                        continue;
                    }
                    match t.positions.entry(id) {
                        Entry::Vacant(e) => {
                            e.insert((o, p));
                        }
                        Entry::Occupied(mut e) if e.get().1 != p => {
                            // Multiple ABR reference points do not establish a unique coordinate.
                            // Keep the address, never select a representative by input order.
                            if !self.omit_ambiguous_positions
                                || !matches!(e.key(), Id::Block(..) | Id::House(..))
                            {
                                return Err(self.conflict(e.get().0, o));
                            }
                            ambiguous.insert(e.key().clone());
                            e.get_mut().1 = None;
                            self.stats.ambiguous_position_ids += 1;
                        }
                        _ => {}
                    }
                }
                Record::Isj(key, a, b) => {
                    // Invalid coordinates still count towards key multiplicity.
                    t.isj.entry(key).or_default().push((o, a, b));
                }
            }
        }
        for id in rejected {
            self.stats.omitted_parcel_ids += 1;
            self.stats.omitted_parcel_rows += parcel_counts[&id];
            t.masters.remove(&id);
            t.positions.remove(&id);
        }
        Ok(t)
    }
    pub fn batch(&mut self, lg: u32) -> Result<Vec<Row>> {
        self.outside.clear();
        let Table {
            masters,
            mut positions,
            mut isj,
        } = self.read(lg)?;
        let city = &self.cities[&lg].1;
        let mut towns = BTreeMap::new();
        let mut keys = BTreeMap::new();
        let mut blocks = BTreeMap::new();
        let mut houses = BTreeMap::<_, BTreeMap<_, _>>::new();
        let mut names = BTreeMap::<String, usize>::new();
        let mut block_ids = BTreeMap::new();
        // Enum order places parents before children, regardless of file or CSV ordering.
        for (id, (o, attr)) in masters {
            let p = positions
                .remove(&id)
                .and_then(|x| x.1)
                .filter(|q| !self.quarantine_outside || !self.outside.contains(q));
            match (id, attr) {
                (Id::Town(t), Attr::Town(stem, c, k, jukyo)) => {
                    let town = format!("{stem}{c}{k}");
                    if (t == 0) != town.is_empty() {
                        return Err(format!("invalid town at {o:?}").into());
                    }
                    let name = abr_key(&stem, &c, &k);
                    keys.insert(t, name.clone());
                    *names.entry(name).or_default() += 1;
                    let n = if k.is_empty() && !stem.is_empty() {
                        chome(&key_of(&c))
                    } else {
                        None
                    };
                    let row = Row {
                        line: o.line,
                        lg_code: lg,
                        pref: city.pref.clone(),
                        county: city.county.clone(),
                        city: city.city.clone(),
                        ward: city.ward.clone(),
                        machiaza_id: t,
                        town,
                        stem,
                        chome: n,
                        jukyo,
                        lat_e7: p.map(|x| x.0),
                        lon_e7: p.map(|x| x.1),
                        ..Row::default()
                    };
                    towns.insert(t, row);
                }
                (id, Attr::Number(a, b, c)) => {
                    let parcel = matches!(id, Id::Parcel(..));
                    let (t, blk, house) = match id {
                        Id::Block(t, b) | Id::Parcel(t, b) => (t, b, false),
                        Id::House(t, b, ..) => (t, b, true),
                        _ => unreachable!(),
                    };
                    let Some(town) = towns.get(&t) else {
                        self.stats.excluded_children += 1;
                        continue;
                    };
                    if town.jukyo == parcel {
                        self.stats.system_mismatch += 1;
                        continue;
                    }
                    if house {
                        let primary = key_of(&a);
                        let (main, embedded) = primary.split_once('-').unwrap_or((&primary, "0"));
                        let branch = if b.is_empty() {
                            embedded.to_owned()
                        } else {
                            key_of(&b)
                        };
                        if main.parse::<u64>().is_ok_and(|n| n >= 1 << 20) {
                            self.stats.rsdt_primary_overflow += 1;
                            continue;
                        }
                        if branch.parse::<u64>().is_ok_and(|n| n >= 4096) {
                            self.stats.rsdt_sub_overflow += 1;
                            continue;
                        }
                    }
                    let Some((n, sub)) = num(&a).and_then(|(n, s)| {
                        if b.is_empty() {
                            Some((n, s))
                        } else if s == 0 {
                            Some((n, key_of(&b).parse().ok()?))
                        } else {
                            None
                        }
                    }) else {
                        if parcel {
                            self.stats.non_numeric_parcels += 1;
                            continue;
                        }
                        self.stats.unsupported_numbers += 1;
                        continue;
                    };
                    if house {
                        let Some(&key) = block_ids.get(&(t, blk)) else {
                            self.stats.excluded_children += 1;
                            continue;
                        };
                        merge(houses.entry(key).or_default(), (n, sub), p, &mut self.stats);
                    } else {
                        self.stats.number(n.into(), sub.into());
                        if !c.is_empty() {
                            self.stats.unsupported_parcels += 1;
                            continue;
                        }
                        let key = (t, (n, sub));
                        merge(&mut blocks, key, p, &mut self.stats);
                        if !parcel {
                            block_ids.insert((t, blk), key);
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        self.stats.excluded_children += positions.len() as u64;
        let mut rows = vec![];
        if towns.is_empty() {
            rows.push(Row {
                no_town: true,
                lg_code: lg,
                pref: city.pref.clone(),
                county: city.county.clone(),
                city: city.city.clone(),
                ward: city.ward.clone(),
                ..Default::default()
            })
        }
        for (t, mut town) in towns {
            let name = keys.remove(&t).ok_or("missing structured key")?;
            let unique = names[&name] == 1 && !name.is_empty();
            let range = (t, (0, 0))..=(t, (u32::MAX, u16::MAX));
            // Only original ABR positions may validate ISJ, never other supplements.
            let rep = town
                .lat_e7
                .zip(town.lon_e7)
                .filter(|p| !self.outside.contains(p));
            let mut children = Vec::new();
            for (key, (_, p)) in blocks.range(range.clone()) {
                for &(a, b) in p.iter().chain(
                    houses
                        .get(key)
                        .into_iter()
                        .flatten()
                        .filter_map(|(_, (_, p))| p.as_ref()),
                ) {
                    if !self.outside.contains(&(a, b)) {
                        children.push((a, b));
                    }
                }
            }
            // Freeze unique, missing, in-polygon matches before assigning any
            // coordinates. Neither collisions nor other towns can move the median.
            let mut candidates = Vec::new();
            let targets = std::iter::once((None, town.lat_e7.is_none())).chain(
                blocks
                    .range(range.clone())
                    .map(|(k, (_, p))| (Some(k.1), p.is_none())),
            );
            for (number, missing) in targets {
                let Some(mut items) =
                    isj.remove(&(name.clone(), number, number.map(|_| town.jukyo)))
                else {
                    continue;
                };
                if !unique || items.len() != 1 {
                    self.stats.isj_collisions += items.len() as u64;
                    continue;
                }
                if !missing {
                    self.stats.isj_existing += 1;
                    continue;
                }
                let (o, a, b) = items.pop().ok_or("empty candidate")?;
                if let Some(point) = self.point(lg, o, &a, &b, None)? {
                    candidates.push((number, point, o, a, b));
                }
            }
            let median =
                (children.is_empty() && rep.is_none() && !candidates.is_empty()).then(|| {
                    (
                        median_e7(candidates.iter().map(|(_, p, ..)| p.0).collect()),
                        median_e7(candidates.iter().map(|(_, p, ..)| p.1).collect()),
                    )
                });
            let mut accepted = BTreeMap::new();
            for (number, candidate, o, a, b) in candidates {
                let kx = 111.0e-7 * (candidate.0 as f64 * 1e-7).to_radians().cos();
                let limit = self.margin * self.margin;
                let close = |(y, x): Point| {
                    ((y - candidate.0) as f64 * 111.0e-7).powi(2)
                        + ((x - candidate.1) as f64 * kx).powi(2)
                        <= limit
                };
                if let Some(center) = median {
                    if !close(center) {
                        self.reject(lg, o, &a, &b, "isj_median_distance")?;
                        continue;
                    }
                    self.stats.isj_supplements_no_abr_ref += 1;
                } else if !children.iter().copied().any(close) {
                    if !rep.is_some_and(close) {
                        self.reject(lg, o, &a, &b, "town_distance")?;
                        continue;
                    }
                    if children.is_empty() {
                        self.stats.isj_supplements_town_rep_only += 1;
                    } else {
                        self.stats.isj_supplements_rep_fallback += 1;
                    }
                }
                accepted.insert(number, candidate);
            }
            if let Some((a, b)) = accepted.remove(&None) {
                town.lat_e7 = Some(a);
                town.lon_e7 = Some(b);
                town.town_isj = true
            }
            let start = rows.len();
            for (key, (same, p)) in blocks.range(range) {
                let mut row = town.clone();
                (row.block, row.branch) = key.1;
                let extra = accepted.remove(&Some(key.1));
                row.block_same = *same;
                row.block_isj = extra.is_some();
                let point = p.or(extra);
                row.block_lat = point.map(|p| p.0);
                row.block_lon = point.map(|p| p.1);
                if let Some(list) = houses.remove(key) {
                    row.houses = list
                        .into_iter()
                        .map(|((n, sub), (same, p))| (n, sub, p, same))
                        .collect();
                }
                rows.push(row);
            }
            if start == rows.len() {
                town.no_block = true;
                rows.push(town)
            }
        }
        for ((name, _, _), v) in isj {
            if v.len() > 1 || names.get(&name).is_some_and(|&n| n > 1) {
                self.stats.isj_collisions += v.len() as u64
            } else {
                self.stats.isj_unmatched += 1
            }
        }
        Ok(rows)
    }
}
