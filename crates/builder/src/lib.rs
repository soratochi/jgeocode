mod compact;
mod stream;
fn rank(iter: impl Iterator<Item = bool>) -> Vec<u32> {
    let mut v = vec![];
    let mut n = 0;
    for (i, b) in iter.enumerate() {
        if i % 32 == 0 {
            v.extend([n, 0]);
        }
        if b {
            *v.last_mut().unwrap() |= 1 << (i % 32);
            n += 1
        }
    }
    v
}
/// Compact retains Lite's validation grid until all source audits finish.
pub fn build_compact(
    dir: &Path,
    out: impl std::io::Write + std::io::Seek,
    log: &mut dyn std::io::Write,
) -> Result<Build> {
    produce(dir, true, true, None, out, Some(log))
}

use stream::{Column, Section};
mod multi;
mod spatial;
mod tree;
pub use multi::SpatialValidator;
mod trie;
use bytemuck::{Pod, Zeroable};
use jgeocode_format::*;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};
use trie::*;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[derive(Deserialize, Debug, Clone, Default)]
struct Row {
    #[serde(skip)]
    no_town: bool,
    #[serde(skip)]
    block_same: bool,
    // Multi-file input stores the address text once per block.
    #[serde(skip)]
    houses: Vec<House>,
    #[serde(skip)]
    no_block: bool,
    #[serde(skip)]
    town_isj: bool,
    #[serde(skip)]
    block_isj: bool,
    #[serde(skip)]
    line: u64,
    lg_code: u32,
    pref: String,
    county: String,
    city: String,
    ward: String,
    machiaza_id: u32,
    town: String,
    stem: String,
    chome: Option<u16>,
    aliases: String,
    jukyo: bool,
    block: u32,
    branch: u16,
    rsdt: Option<u32>,
    rsdt_sub: Option<u16>,
    lat_e7: Option<i32>,
    lon_e7: Option<i32>,
    block_lat: Option<i32>,
    block_lon: Option<i32>,
    rsdt_lat: Option<i32>,
    rsdt_lon: Option<i32>,
}
type House = (u32, u16, Option<(i32, i32)>, bool);
fn align(v: &mut Vec<u8>) {
    v.resize(v.len().next_multiple_of(64), 0)
}
fn col<T: Pod>(v: &[T]) -> (usize, &[u8]) {
    (v.len(), bytemuck::cast_slice(v))
}
fn compound(cols: &[(usize, &[u8])]) -> Result<Vec<u8>> {
    let mut h = SubHeader::zeroed();
    let mut v = vec![0; 64];
    for (i, &(n, bytes)) in cols.iter().enumerate() {
        align(&mut v);
        h.offsets[i] = v.len().try_into()?;
        h.counts[i] = n.try_into()?;
        v.extend(bytes)
    }
    v[..64].copy_from_slice(bytemuck::bytes_of(&h));
    Ok(v)
}
#[derive(Default)]
struct Pool {
    v: Vec<u8>,
    offsets: BTreeMap<String, u32>,
}
impl Pool {
    fn span(&mut self, name: &str, flags: u16) -> Result<StrSpan> {
        let offset = if let Some(&o) = self.offsets.get(name) {
            o
        } else {
            let o = self.v.len().try_into()?;
            self.offsets.insert(name.into(), o);
            self.v.extend(name.as_bytes());
            o
        };
        Ok(StrSpan {
            offset,
            len: name.len().try_into()?,
            flags,
        })
    }
}
#[derive(Default)]
struct Deltas {
    lat: Vec<i16>,
    lon: Vec<i16>,
    flags: Vec<u8>,
}
impl Deltas {
    fn push(
        &mut self,
        p: Option<CoordE7>,
        q: Option<CoordE7>,
        scale: i32,
        overflow: &mut Vec<CoordE7>,
        offset: usize,
    ) -> Result<()> {
        let delta = p.zip(q).and_then(|(p, q)| {
            let a = q.lat_e7.checked_sub(p.lat_e7)?;
            let b = q.lon_e7.checked_sub(p.lon_e7)?;
            if a % scale != 0 || b % scale != 0 {
                return None;
            }
            Some((
                i16::try_from(a / scale).ok()?,
                i16::try_from(b / scale).ok()?,
            ))
        });
        let src = if scale == 10 { 4 } else { 2 };
        let (a, b, f) = match (q, delta) {
            (None, _) => (0, 0, 0),
            (_, Some((a, b))) => (a, b, src),
            (Some(q), None) => {
                let i = u32::try_from(offset + overflow.len())?;
                overflow.push(q);
                (i as i16, (i >> 16) as i16, src | FLAG_COORD_OVERFLOW)
            }
        };
        self.lat.push(a);
        self.lon.push(b);
        self.flags.push(f);
        Ok(())
    }
}
fn coord(a: Option<i32>, b: Option<i32>) -> Result<Option<CoordE7>> {
    match (a, b) {
        (None, None) => Ok(None),
        (Some(lat_e7 @ 200000000..=460000000), Some(lon_e7 @ 1220000000..=1540000000)) => {
            Ok(Some(CoordE7 { lat_e7, lon_e7 }))
        }
        _ => Err("invalid coordinate pair".into()),
    }
}
fn muni_keys(k: &mut Keys<u16>, r: &Row, m: u16) {
    // Only administrative boundaries may introduce optional spaces.
    for pref in [true, false] {
        for county in [true, false] {
            if !county && r.county.is_empty() {
                continue;
            }
            for ward in [true, false] {
                if !ward && r.ward.is_empty() {
                    continue;
                }
                let mut parts = Vec::new();
                let mut flags = 0;
                if pref {
                    parts.push(&r.pref)
                } else {
                    flags |= PREF_OMITTED
                }
                if county {
                    if !r.county.is_empty() {
                        parts.push(&r.county)
                    }
                } else {
                    flags |= GUN_OMITTED
                }
                parts.push(&r.city);
                if ward {
                    if !r.ward.is_empty() {
                        parts.push(&r.ward)
                    }
                } else {
                    flags |= WARD_OMITTED
                }
                for mask in 0..(1 << (parts.len() - 1)) {
                    let mut key = String::new();
                    for (i, p) in parts.iter().enumerate() {
                        if i > 0 && mask & (1 << (i - 1)) != 0 {
                            key.push(' ')
                        }
                        key.push_str(p)
                    }
                    k.add(key, flags, m)
                }
            }
        }
    }
    if !r.ward.is_empty() {
        k.add(r.ward.clone(), PREF_OMITTED, m)
    }
}
fn kanji(n: u16) -> String {
    let mut out = String::new();
    for (scale, unit) in [(1000, "千"), (100, "百"), (10, "十"), (1, "")] {
        let d = n / scale % 10;
        if d == 0 {
            continue;
        }
        if d != 1 || scale == 1 {
            out.push("〇一二三四五六七八九".chars().nth(d as usize).unwrap())
        }
        out.push_str(unit)
    }
    out
}
fn spellings(name: &str) -> Vec<String> {
    let mut v = vec![];
    for (a, b) in [
        ('ヶ', 'ケ'),
        ('ケ', 'ヶ'),
        ('が', 'ヶ'),
        ('ヶ', 'が'),
        ('ノ', '之'),
        ('之', 'ノ'),
        ('髙', '高'),
        ('高', '髙'),
        ('﨑', '崎'),
        ('崎', '﨑'),
    ] {
        if name.contains(a) {
            v.push(name.replace(a, &b.to_string()))
        }
    }
    v
}
fn jo(stem: &str) -> Option<[String; 3]> {
    let s = key_of(stem);
    let mut it = s.chars();
    let dir = it.next()?;
    let tail = it.next_back()?;
    if !"北南東西".contains(dir) || !"北南東西".contains(tail) {
        return None;
    }
    let mid = it.as_str();
    let raw = mid.strip_suffix('条').unwrap_or(mid);
    let n = raw
        .parse::<u16>()
        .ok()
        .or_else(|| (1..=99).find(|&n| kanji(n) == raw))?;
    if !(1..=9999).contains(&n) {
        return None;
    }
    Some([
        format!("{dir}{n}条{tail}"),
        format!("{dir}{}条{tail}", kanji(n)),
        format!("{dir}{n}{tail}"),
    ])
}
fn consistent(a: &Row, b: &Row) -> Result<()> {
    let same_town = a.machiaza_id == b.machiaza_id;
    let same_block = same_town && (a.block, a.branch) == (b.block, b.branch);
    if (&a.pref, &a.county, &a.city, &a.ward) != (&b.pref, &b.county, &b.city, &b.ward)
        || same_town
            && (
                &a.town, &a.stem, a.chome, &a.aliases, a.jukyo, a.lat_e7, a.lon_e7,
            ) != (
                &b.town, &b.stem, b.chome, &b.aliases, b.jukyo, b.lat_e7, b.lon_e7,
            )
        || same_block && (a.block_lat, a.block_lon) != (b.block_lat, b.block_lon)
    {
        return Err(format!(
            "abr.csv lines {} and {}: conflicting attributes for {}",
            a.line.min(b.line),
            a.line.max(b.line),
            a.lg_code
        )
        .into());
    }
    Ok(())
}
pub struct Build {
    pub bytes: Vec<u8>,
    pub audit: Value,
    pub quarantine: Vec<Value>,
}
pub fn build(dir: impl AsRef<Path>) -> Result<Build> {
    build_with_validator(dir, None)
}
fn legacy(dir: &Path, source: &mut Value) -> Result<Vec<Row>> {
    let raw = fs::read(dir.join("abr.csv"))?;
    let hash = format!("{:x}", Sha256::digest(&raw));
    if source["sha256"].as_str().is_some_and(|h| h != hash) {
        return Err("abr.csv の SHA-256 が source.json の値と一致しません".into());
    }
    source["sha256"] = json!(hash);
    let mut reader = csv::Reader::from_reader(raw.as_slice());
    let headers = reader.headers()?.clone();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record?;
        let mut row: Row = record.deserialize(Some(&headers))?;
        row.line = record.position().ok_or("missing CSV position")?.line();
        rows.push(row)
    }
    if rows.is_empty() {
        return Err("empty source".into());
    }
    for r in &rows {
        if !validate_lg_code(r.lg_code)
            || r.machiaza_id > 9999999
            || r.town.is_empty() != (r.machiaza_id == 0)
            || r.pref.is_empty()
            || r.city.is_empty()
            || r.chome.is_some() == r.stem.is_empty()
        {
            return Err(format!("invalid row {r:?}").into());
        }
    }
    rows.sort_by_key(|r| {
        (
            r.lg_code,
            r.machiaza_id,
            r.block,
            r.branch,
            r.rsdt,
            r.rsdt_sub,
        )
    });
    for pair in rows.windows(2) {
        if pair[0].lg_code == pair[1].lg_code {
            consistent(&pair[0], &pair[1])?
        }
    }

    Ok(rows)
}
pub fn build_with_validator(
    dir: impl AsRef<Path>,
    validator: Option<&dyn SpatialValidator>,
) -> Result<Build> {
    build_profile(dir, false, validator)
}
pub fn build_profile(
    dir: impl AsRef<Path>,
    lite: bool,
    external: Option<&dyn SpatialValidator>,
) -> Result<Build> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut result = produce(dir.as_ref(), lite, false, external, &mut bytes, None)?;
    result.bytes = bytes.into_inner();
    Ok(result)
}

/// Stream a dictionary into a new, empty seekable destination.
/// The caller owns the destination and must discard it on failure.
pub fn build_to(dir: &Path, lite: bool, out: impl std::io::Write + std::io::Seek) -> Result<Build> {
    produce(dir, lite, false, None, out, None)
}

/// As build_to, but stream the quarantine JSONL instead of retaining it in memory.
pub fn build_with_log(
    dir: &Path,
    lite: bool,
    out: impl std::io::Write + std::io::Seek,
    log: &mut dyn std::io::Write,
) -> Result<Build> {
    produce(dir, lite, false, None, out, Some(log))
}
fn produce<'a>(
    dir: &Path,
    lite: bool,
    compact: bool,
    external: Option<&'a dyn SpatialValidator>,
    out: impl std::io::Write + std::io::Seek,
    log: Option<&'a mut dyn std::io::Write>,
) -> Result<Build> {
    let scratch = multi::Scratch::create()?;
    let tmp = &scratch.0;
    let raw_source = fs::read(dir.join("source.json"))?;
    let mut source: Value = serde_json::from_slice(
        raw_source
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&raw_source),
    )?;
    for field in ["name", "url", "license", "processing"] {
        if source[field].as_str().is_none_or(str::is_empty) {
            return Err("missing attribution".into());
        }
    }
    let snapshot = source["snapshot"].as_u64().ok_or("snapshot")?.try_into()?;
    let started = std::time::Instant::now();
    let mut tree = tree::Tree::new(tmp)?;
    let mut input = source
        .get("files")
        .map(|_| multi::Input::new(dir, &source, snapshot, None))
        .transpose()?;
    let codes = input.as_ref().map_or_else(|| vec![0], multi::Input::codes);
    if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
        eprintln!("partition {:?}", started.elapsed());
    }
    let geo = spatial::Land::load(dir, &source, &codes)?;
    if lite && geo.is_none() {
        return Err("lite requires boundary.geojson".into());
    }
    let has_geo = geo.is_some();
    let mut legacy_rows = if input.is_none() {
        legacy(dir, &mut source)?
    } else {
        vec![]
    };
    let mut spatial_sections = vec![];
    let mut spatial_stats = Value::Null;
    if let Some(land) = geo {
        let mut ids = if input.is_some() {
            codes.clone()
        } else {
            legacy_rows.iter().map(|r| r.lg_code).collect()
        };
        ids.dedup();
        let grid = land.grid(&ids, lite)?;
        drop(land);
        spatial_stats = grid.stats();
        for (k, v) in grid.sections()? {
            spatial_sections.push(Section::save(tmp, k, &v)?);
        }
        if let Some(i) = input.as_mut() {
            i.grid = Some(spatial::Lookup::new(tmp, grid, ids)?);
        }
        if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
            eprintln!("grid complete {:?}", started.elapsed());
        }
    }
    if let Some(i) = input.as_mut() {
        i.validator = external;
        i.log = log;
    }
    let polygon = input.is_some() && (has_geo || external.is_some());
    let mut metrics = multi::Stats::default();
    let mut records = 0;
    let mut prefs = std::collections::BTreeSet::new();
    let mut pool = Pool::default();
    let mut mk = Keys::new();
    let mut mt = Forest::new();
    let mut tt = Forest::new();
    let mut fc = Front::default();
    let (mut lg, mut pref, mut names, mut roots, mut empty, mut towns) =
        (vec![], vec![], vec![], vec![], vec![], vec![0u32]);
    let (mut parents, mut ids, mut tn, mut lat, mut lon, mut flags, mut blocks) =
        (vec![], vec![], vec![], vec![], vec![], vec![], vec![0u32]);
    let (mut bk, mut bd, mut addresses, mut rk, mut rd) = (
        vec![],
        Deltas::default(),
        vec![0u32],
        vec![],
        Deltas::default(),
    );
    let mut overflow = vec![];
    let mut bc = (0..5)
        .map(|i| Column::new(tmp, &format!("block{i}")))
        .collect::<Result<Vec<_>>>()?;
    let mut rc = (0..4)
        .map(|i| Column::new(tmp, &format!("house{i}")))
        .collect::<Result<Vec<_>>>()?;
    let mut oc = Column::new(tmp, "overflow")?;
    let (mut block_supplements, mut missing_blocks, mut missing_houses) = (0usize, 0usize, 0usize);
    let mut chomes = vec![];
    let mut collisions = 0;
    let mut aliases = 0;
    for code in codes {
        let rows = if let Some(input) = &mut input {
            input.batch(code)?
        } else {
            std::mem::take(&mut legacy_rows)
        };
        records += rows
            .iter()
            .filter(|r| !r.no_town)
            .map(|r| r.houses.len().max(1))
            .sum::<usize>();
        for group in rows.chunk_by(|a, b| a.lg_code == b.lg_code) {
            let r = &group[0];
            let m = u16::try_from(lg.len())?;
            if prefs.insert(key_of(&r.pref)) {
                mk.add(r.pref.clone(), PREF_ONLY, m)
            }
            muni_keys(&mut mk, r, m);
            lg.push(r.lg_code);
            pref.push((r.lg_code / 10000) as u8);
            let mf = match r.city.as_str() {
                "京都市" => HAS_KYOTO_TOORINA,
                _ if r.pref == "北海道" => HAS_HOKKAIDO_JO,
                _ => 0,
            };
            names.push(pool.span(&format!("{}{}{}{}", r.pref, r.county, r.city, r.ward), mf)?);
            let mut points = vec![];
            let mut add = |p: Option<CoordE7>, id: usize, level: u8, src: u8, same: bool| {
                if has_geo && !lite {
                    if let Some(p) = p {
                        points.push(RevPoint {
                            lat_e7: p.lat_e7,
                            lon_e7: p.lon_e7,
                            ref_id: id as u32,
                            level_and_flags: level
                                | (src << 3)
                                | if same { HAS_COINCIDENT_POINTS } else { 0 },
                            reserved: [0; 3],
                        })
                    }
                }
            };
            let mut tk = Keys::new();
            let mut missing = u32::MAX;
            let mut stems = BTreeMap::<(String, u16), Vec<ChomeEntry>>::new();
            let mut expansions = BTreeMap::<u32, usize>::new();
            let mut kyoto = BTreeMap::new();
            let actual = if r.no_town { &[][..] } else { group };
            for town in actual.chunk_by(|a, b| a.machiaza_id == b.machiaza_id) {
                let r = &town[0];
                let t = u32::try_from(ids.len())?;
                if mf == HAS_KYOTO_TOORINA {
                    *kyoto.entry(&r.town).or_insert(0) += 1;
                }
                let base = coord(r.lat_e7, r.lon_e7)?;
                add(base, t as usize, 3, if r.town_isj { 4 } else { 3 }, false);
                parents.push(m);
                ids.push(r.machiaza_id);
                tn.push(pool.span(&r.town, 0)?);
                lat.push(r.lat_e7.unwrap_or_default());
                lon.push(r.lon_e7.unwrap_or_default());
                flags.push(
                    u8::from(r.jukyo)
                        | if r.town_isj {
                            8
                        } else if base.is_some() {
                            6
                        } else {
                            0
                        },
                );
                let post = |entry_flags| TownPosting {
                    target_id: t,
                    entry_flags,
                    chome_count: 0,
                };
                if r.town.is_empty() {
                    missing = t
                } else {
                    tk.add(r.town.clone(), 0, post(0));
                    if let Some(short) = r
                        .town
                        .strip_prefix("大字")
                        .or_else(|| r.town.strip_prefix('字'))
                        .filter(|short| !short.is_empty())
                    {
                        tk.add(short.into(), 0, post(IS_ALIAS | OAZA_OMITTED))
                    }
                    let generated = spellings(if r.chome.is_some() { &r.stem } else { &r.town });
                    let alt = r
                        .aliases
                        .split('|')
                        .filter(|x| !x.is_empty())
                        .chain(generated.iter().map(String::as_str));
                    if let Some(n) = r.chome {
                        let mut variants = BTreeMap::new();
                        for (stem, f) in
                            std::iter::once((r.stem.as_str(), 0)).chain(alt.map(|x| (x, IS_ALIAS)))
                        {
                            variants.entry(key_of(stem)).or_insert(f);
                            if let Some(short) = stem
                                .strip_prefix("大字")
                                .or_else(|| stem.strip_prefix('字'))
                                .filter(|s| !s.is_empty())
                            {
                                variants
                                    .entry(key_of(short))
                                    .or_insert(IS_ALIAS | OAZA_OMITTED);
                            }
                            if mf & HAS_HOKKAIDO_JO != 0 {
                                if let Some(forms) = jo(stem) {
                                    for form in forms {
                                        variants.entry(form).or_insert(f);
                                    }
                                }
                            }
                        }
                        for (key, f) in variants {
                            for (num, flag) in [(n.to_string(), CHOME_ARABIC), (kanji(n), 0)] {
                                if n == 0 || n > 9999 && flag == 0 {
                                    continue;
                                }
                                let full = format!("{key}{num}丁目");
                                if full != key_of(&r.town) {
                                    tk.add(full, 0, post(f | flag))
                                }
                            }
                            stems.entry((key, f)).or_default().push(ChomeEntry {
                                chome_num: n,
                                reserved: 0,
                                town_idx: t,
                            });
                        }
                    } else {
                        for key in alt {
                            tk.add(key.into(), 0, post(IS_ALIAS))
                        }
                    }
                }
                for block in town.chunk_by(|a, b| (a.block, a.branch) == (b.block, b.branch)) {
                    let b = &block[0];
                    if lite || b.no_block {
                        continue;
                    }
                    if input.is_none() {
                        metrics.number(b.block.into(), b.branch.into())
                    }
                    let point = coord(b.block_lat, b.block_lon)?;
                    add(
                        point,
                        bc[0].count + bk.len(),
                        4,
                        if b.block_isj { 4 } else { 2 },
                        b.block_same,
                    );
                    bk.push((u64::from(b.block) << 16) | u64::from(b.branch));
                    bd.push(base, point, 10, &mut overflow, oc.count)?;
                    if b.block_isj {
                        let f = bd.flags.last_mut().unwrap();
                        *f = 8 | (*f & FLAG_COORD_OVERFLOW);
                    }
                    for s in block {
                        let single = s.rsdt.map(|n| {
                            (
                                n,
                                s.rsdt_sub.unwrap_or(0),
                                s.rsdt_lat.zip(s.rsdt_lon),
                                false,
                            )
                        });
                        if s.rsdt.is_some() && s.rsdt_lat.is_some() != s.rsdt_lon.is_some() {
                            return Err("invalid coordinate pair".into());
                        }
                        for (n, sub, p, same) in single.into_iter().chain(s.houses.iter().copied())
                        {
                            let sub = u32::from(sub);
                            if n >= 1 << 20 || sub >= 4096 {
                                return Err("rsdt out of range".into());
                            }
                            let key = (n << 12) | sub;
                            if (rc[0].count + rk.len()) > *addresses.last().unwrap() as usize
                                && rk.last() == Some(&key)
                            {
                                return Err("duplicate rsdt".into());
                            }
                            rk.push(key);
                            let q = p
                                .map(|(a, b)| coord(Some(a), Some(b)))
                                .transpose()?
                                .flatten();
                            add(q, (rc[0].count + rk.len()) - 1, 5, 1, same);
                            rd.push(point, q, 1, &mut overflow, oc.count)?;
                        }
                    }
                    addresses.push((rc[0].count + rk.len()).try_into()?);
                }
                blocks.push((bc[0].count + bk.len()).try_into()?);
            }
            for ((key, f), mut entries) in stems {
                entries.sort_by_key(|e| e.chome_num);
                if tk
                    .0
                    .get(&key)
                    .is_some_and(|(_, v)| v.iter().any(|p| p.entry_flags & CHOME_STEM == 0))
                {
                    collisions += 1
                }
                tk.add(
                    key,
                    0,
                    TownPosting {
                        target_id: chomes.len().try_into()?,
                        entry_flags: CHOME_STEM | f,
                        chome_count: entries.len().try_into()?,
                    },
                );
                chomes.extend(entries);
            }
            for (_, v) in tk.0.values_mut() {
                v.sort_by_key(|p| (p.entry_flags & CHOME_STEM, p.target_id, p.entry_flags));
                v.dedup_by_key(|p| (p.entry_flags & CHOME_STEM, p.target_id));
                for p in v.iter() {
                    if p.entry_flags & CHOME_STEM == 0 {
                        *expansions.entry(p.target_id).or_default() += 1
                    } else {
                        let start = p.target_id as usize;
                        for e in &chomes[start..start + p.chome_count as usize] {
                            *expansions.entry(e.town_idx).or_default() += 1
                        }
                    }
                }
                if v.len() > 1 {
                    if v.iter().any(|p| p.entry_flags & IS_ALIAS != 0) {
                        aliases += 1
                    }
                    for p in v {
                        p.entry_flags |= AMBIGUOUS
                    }
                }
            }
            let stats = input.as_mut().map_or(&mut metrics, |x| &mut x.stats);
            stats.kyoto(kyoto.values().filter(|&&n| n > 1).sum());
            for (idx, town) in actual
                .chunk_by(|a, b| a.machiaza_id == b.machiaza_id)
                .enumerate()
            {
                stats.town(
                    &town[0],
                    expansions
                        .get(&(*towns.last().unwrap() + idx as u32))
                        .copied()
                        .unwrap_or_default(),
                )
            }
            block_supplements += bd.flags.iter().filter(|&&x| x & 14 == 8).count();
            missing_blocks += bd.flags.iter().filter(|&&x| x & 14 == 0).count();
            missing_houses += rd.flags.iter().filter(|&&x| x & 14 == 0).count();
            bc[0].append(&std::mem::take(&mut bk))?;
            bc[1].append(&bd.lat)?;
            bc[2].append(&bd.lon)?;
            bc[3].append(&bd.flags)?;
            bd = Deltas::default();
            // Keep the trailing sentinel for the next municipality.
            bc[4].append(&addresses[..addresses.len() - 1])?;
            addresses = vec![*addresses.last().ok_or("missing CSR sentinel")?];
            rc[0].append(&std::mem::take(&mut rk))?;
            rc[1].append(&rd.lat)?;
            rc[2].append(&rd.lon)?;
            rc[3].append(&rd.flags)?;
            rd = Deltas::default();
            oc.append(&std::mem::take(&mut overflow))?;
            tree.pack(points)?;
            roots.push(if compact {
                fc.insert(tk)?
            } else {
                tt.insert(tk)?
            });
            empty.push(missing);
            towns.push(ids.len().try_into()?);
        }
    }
    if lg.is_empty() {
        return Err("no active towns".into());
    }
    bc[4].append(&addresses)?;
    let (metrics, quarantine) = input.map_or((metrics, vec![]), |x| (x.stats, x.quarantine));
    let multi = mk.0.values().filter(|(_, v)| v.len() > 1).count();
    mt.insert(mk)?;
    let supplements = flags.iter().filter(|&&x| x & 14 == 8).count() + block_supplements;
    let missing = flags.iter().filter(|&&x| x & 14 == 0).count() + missing_blocks + missing_houses;
    let mut stats = json!({
    "municipalities":lg.len(),
    "towns":ids.len(),
    "blocks":bc[0].count,
    "rsdt":rc[0].count,
    "records":records,
    "missing_coords":missing,
    "abr_missing":missing+supplements,
    "isj_supplements":supplements,
    "isj_town_supplements":flags.iter().filter(|&&x| x & 14 == 8).count(),
    "isj_block_supplements":block_supplements,
    "abr_missing_towns":flags.iter().filter(|&&x| matches!(x & 14, 0 | 8)).count(),
    "abr_missing_blocks":missing_blocks+block_supplements,
    "quarantined":metrics.quarantine_reasons.values().sum::<u64>(),
    "polygon_checked":polygon,
    "multi_muni_keys":multi,
    "chome_collisions":collisions,
    "alias_collisions":aliases
    });
    stats
        .as_object_mut()
        .unwrap()
        .extend(serde_json::to_value(&metrics)?.as_object().unwrap().clone());
    if compact {
        drop(spatial_sections);
        spatial_sections = compact::convert(tmp, &lat, &lon, &flags, &lg, &mut spatial_stats)?;
        source["profile"] = json!("compact");
        source["boundary_tolerance_m"] = json!(10);
        source["coastline_margin_m"] = json!(0);
        source["coastal_margin_m"] = json!(0);
        stats["compact"] = spatial_stats["compact"].clone();
    }
    let mut short_lat = vec![];
    let mut short_lon = vec![];
    let mut ranks = vec![];
    if compact {
        ranks = rank(flags.iter().map(|f| f & 14 != 0));
        for (i, f) in flags.iter().enumerate() {
            if f & 14 != 0 {
                short_lat.push(lat[i]);
                short_lon.push(lon[i]);
            }
        }
    }
    let meta = json!({"profile":if compact{"compact"}else if lite{"Lite"}else{"Standard-Raw"},"source":source,"stats":stats});
    use SectionKind::*;
    let small = vec![
        (Metadata, serde_json::to_vec(&meta)?),
        (StringPool, pool.v),
        (TrieMuni, mt.finish()?),
        if compact {
            (TrieTownFC, fc.finish()?)
        } else {
            (TrieTown, tt.finish()?)
        },
        (ChomeTable, col(&chomes).1.to_vec()),
        (
            MuniTable,
            compound(&[
                col(&lg),
                col(&pref),
                col(&names),
                col(&roots),
                col(&empty),
                col(&towns),
                col(&tree.offsets),
            ])?,
        ),
        (
            TownSoA,
            compound(
                &[
                    col(&parents),
                    col(&ids),
                    col(&tn),
                    col(if compact { &short_lat } else { &lat }),
                    col(if compact { &short_lon } else { &lon }),
                    col(&flags),
                    col(&blocks),
                    col(&ranks),
                ][..if compact { 8 } else { 7 }],
            )?,
        ),
    ];
    let mut sections = vec![];
    for (kind, bytes) in small {
        sections.push(Section::save(tmp, kind, &bytes)?);
    }
    if !lite {
        sections.push(Section::grouped(BlockSoA, bc)?);
        sections.push(Section::grouped(RsdtSoA, rc)?);
        sections.push(Section::raw(CoordOverflow, oc));
    }
    let mut audit = meta;
    let mut outside_muni = BTreeMap::<u32, u64>::new();
    for (&(lg, _), &n) in &metrics.outside {
        *outside_muni.entry(lg).or_default() += n;
    }
    let mut ranked: Vec<_> = metrics.outside.into_iter().collect();
    ranked.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    ranked.truncate(50);
    audit["abr_outside_top_towns"] = json!(ranked);
    audit["abr_outside_by_muni"] = json!(outside_muni);
    let mut profile_flags = (ProfileFlags::HAS_BLOCK | ProfileFlags::HAS_RSDT).bits();
    if lite {
        profile_flags = if compact {
            ProfileFlags::COMPACT.bits()
        } else {
            0
        };
    }
    if std::env::var_os("JGEOCODE_TIMINGS").is_some() {
        eprintln!("tables {:?}", started.elapsed());
    }
    if has_geo {
        profile_flags |= ProfileFlags::HAS_REV.bits();
        audit["spatial"] = spatial_stats;
        audit["spatial"]["coincident_points"] = json!(
            tree.duplicates as u64
                + audit["stats"]["merged_same_coord"]
                    .as_u64()
                    .unwrap_or_default()
        );
        audit["spatial"]["polygon_checked"] = json!(polygon);
        sections.append(&mut spatial_sections);
        if !lite {
            sections.push(tree.section(tmp)?)
        } else {
            let mut offsets = vec![0u32];
            let mut local = Vec::new();
            for pair in towns.windows(2) {
                let start = pair[0] as usize;
                let mut rows: Vec<_> = (start..pair[1] as usize)
                    .filter(|&i| flags[i] & 14 != 0)
                    .collect();
                rows.sort_unstable_by_key(|&i| (lat[i], lon[i], i));
                local.extend(rows.into_iter().map(|i| (i - start) as u32));
                offsets.push(local.len().try_into()?);
            }
            let bytes = if towns.windows(2).any(|w| w[1] - w[0] > 65536) {
                compound(&[col(&offsets), col(&local)])?
            } else {
                let small: Vec<u16> = local.into_iter().map(|i| i as u16).collect();
                compound(&[col(&offsets), col(&small)])?
            };
            sections.push(Section::save(tmp, TownLatIndex, &bytes)?);
        }
    }

    let h = FileHeader {
        section_count: sections.len() as u16,
        profile_flags,
        abr_snapshot_yyyymmdd: snapshot,
        isj_fiscal_year: source
            .get("isj_fiscal_year")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default(),
        poly_fiscal_year: source
            .get("poly_fiscal_year")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default(),
        ..FileHeader::zeroed()
    };
    stream::emit(out, h, sections, &mut audit)?;
    Ok(Build {
        bytes: vec![],
        audit,
        quarantine,
    })
}

#[test]
fn hokkaido_variants() {
    for s in ["北二十四条西", "北24西", "北２４条西"] {
        assert_eq!(jo(s).unwrap(), ["北24条西", "北二十四条西", "北24西"])
    }
    assert!(jo("本条町").is_none())
}
