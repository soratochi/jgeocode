use super::*;
use MatchLevel::*;
use WarningFlags as W;
use arrayvec::ArrayVec;
use normalize::*;
pub const MAX_AMBIGUOUS_CANDIDATES: usize = 16;
#[derive(Clone, Copy)]
struct MuniCand {
    m: u16,
    end: usize,
    w: W,
}
#[derive(Clone, Copy)]
struct TownCand {
    muni: MuniCand,
    t: Option<u32>,
    end: usize,
    street: usize,
    w: W,
}
impl MuniCand {
    fn alone(self) -> TownCand {
        TownCand {
            muni: self,
            t: None,
            end: self.end,
            street: self.end,
            w: self.w,
        }
    }
}

struct Candidates<T, const N: usize> {
    fixed: ArrayVec<T, N>,
    overflow: usize,
}
impl<T, const N: usize> Candidates<T, N> {
    fn new() -> Self {
        Self {
            fixed: ArrayVec::new(),
            overflow: 0,
        }
    }
    fn push(&mut self, x: T) {
        if self.fixed.try_push(x).is_err() {
            self.overflow += 1
        }
    }
    fn iter(&self) -> impl Iterator<Item = &T> {
        self.fixed.iter()
    }
    fn len(&self) -> usize {
        self.fixed.len() + self.overflow
    }
}
fn rank(
    c: &AmbiguousCandidate,
) -> (
    std::cmp::Reverse<MatchLevel>,
    bool,
    u32,
    u32,
    Option<MachiazaId>,
) {
    let a = &c.resolved;
    (
        std::cmp::Reverse(a.match_level),
        c.warnings.intersects(
            W::SUSPICIOUS_BOUNDARY
                | W::BLOCK_NOT_FOUND
                | W::RSDT_NOT_FOUND
                | W::TRAILING_NUMERIC_RESIDUAL
                | W::COORD_MISSING,
        ),
        c.warnings.bits().count_ones(),
        a.lg_code,
        a.machiaza_id,
    )
}
type Ranked<'i> = ArrayVec<AmbiguousCandidate<'i>, MAX_AMBIGUOUS_CANDIDATES>;

fn insert_ranked<'i>(v: &mut Ranked<'i>, item: AmbiguousCandidate<'i>) {
    // Stable top-k: insert after equal ranks, never prune by match depth.
    let key = rank(&item);
    let pos = v.partition_point(|x| rank(x) <= key);
    if pos < MAX_AMBIGUOUS_CANDIDATES {
        if v.is_full() {
            v.pop();
        }
        v.insert(pos, item)
    }
}
const TOWN_WINDOW: usize = 64;
type Towns = Candidates<TownCand, TOWN_WINDOW>;
type TownKey = (u16, Option<u32>, usize);

impl TownCand {
    fn key(&self) -> TownKey {
        (self.muni.m, self.t, self.end)
    }
}

// On overflow, replay survivors in disjoint batches of the smallest unseen
// keys. Only finalize a key after seeing every route to it in this pass.
#[inline(never)]
fn distinct_towns(
    mut replay: impl FnMut(&mut dyn FnMut(TownCand)),
    mut merge: impl FnMut(&mut TownCand, TownCand),
    mut visit: impl FnMut(TownCand),
) -> u16 {
    let mut after = None;
    let mut count = 0u16;
    loop {
        let mut batch = ArrayVec::<TownCand, TOWN_WINDOW>::new();
        let mut more = false;
        replay(&mut |candidate| {
            let key = candidate.key();
            if after.is_some_and(|last| key <= last) {
                return;
            }
            match batch.binary_search_by_key(&key, TownCand::key) {
                Ok(pos) => {
                    if let Some(old) = batch.get_mut(pos) {
                        merge(old, candidate);
                    }
                }
                Err(pos) => {
                    if batch.is_full() {
                        more = true;
                        if pos == TOWN_WINDOW {
                            return;
                        }
                        batch.pop();
                    }
                    batch.insert(pos, candidate);
                }
            }
        });
        count = count.saturating_add(batch.len() as u16);
        after = batch.last().map(TownCand::key);
        batch.into_iter().for_each(&mut visit);
        // Even after count saturation, later keys may affect rank or reason.
        // Each non-final pass advances the exclusive bound by exactly 64 keys.
        if !more {
            return count;
        }
    }
}

pub(super) fn source(f: u8) -> CoordSource {
    match (f & 14) >> 1 {
        1 => CoordSource::AbrRsdt,
        2 => CoordSource::AbrBlock,
        3 => CoordSource::AbrTown,
        4 => CoordSource::IsjSupplement,
        5 => CoordSource::ParcelCentroid,
        _ => CoordSource::None,
    }
}
fn find<T: Ord>(keys: &[T], offsets: &[u32], i: usize, key: T) -> Option<usize> {
    let r = range(offsets, i)?;
    let start = r.start;
    start.checked_add(keys.get(r)?.binary_search(&key).ok()?)
}
impl Dict<'_> {
    pub fn geocode<'i>(&self, input: &'i str) -> GeocodeResult<'i> {
        self.try_forward(input).unwrap_or(GeocodeResult {
            status: GeocodeStatus::Unresolved(UnresolvedReason::InvalidDictionary),
            warnings: W::empty(),
            input_byte_len: input.len().try_into().unwrap_or(u32::MAX),
        })
    }
    pub fn try_forward<'i>(&self, input: &'i str) -> Result<GeocodeResult<'i>, HeaderError> {
        let s = Scan::new(input);
        let mut out = GeocodeResult {
            status: GeocodeStatus::Unresolved(if s.text.trim().is_empty() {
                UnresolvedReason::EmptyInput
            } else {
                UnresolvedReason::NoMunicipalityMatch
            }),
            warnings: s.warnings,
            input_byte_len: input.len().try_into().unwrap_or(u32::MAX),
        };
        self.view()?.search(&s, &mut out);
        Ok(out)
    }
}
impl View<'_> {
    fn matches(&self, s: &Scan, m: MuniCand, start: usize, mut emit: impl FnMut(TownCand)) {
        let Some(&root) = self.roots.get(m.m as usize) else {
            return;
        };
        // Only shorten the jo number in a Hokkaido directional prefix.
        let text = s.rest(start);
        let mut key = arrayvec::ArrayString::<MAX_ADDR_SCAN_BYTES>::new();
        let mut removed = 0;
        if self
            .names
            .get(m.m as usize)
            .is_some_and(|n| n.flags & HAS_HOKKAIDO_JO != 0)
            && text.starts_with(['北', '南', '東', '西'])
        {
            if let Some(tail) = text.get(3..) {
                let short = tail.trim_start_matches('0');
                if short.starts_with(|c: char| c.is_ascii_digit()) {
                    removed = tail.len() - short.len();
                    key.push_str(text.get(..3).unwrap_or_default());
                    key.push_str(short);
                }
            }
        }
        // A zero-padded number after a standalone direction town belongs
        // to the residual unless the input explicitly says 丁目.
        let mut standalone = false;
        if removed > 0 {
            if let Some(direction) = text.get(..3) {
                self.tt.prefixes(root, direction, |len, p| {
                    standalone |= len == 3 && p.entry_flags & CHOME_STEM == 0;
                });
            }
        }
        self.tt.prefixes(
            root,
            if removed > 0 { key.as_str() } else { text },
            |len, p| {
                let len = if len > 3 { len + removed } else { len };
                let at = start + len;
                let rest = s.rest(at);
                {
                    let mut w = m.w;
                    if p.entry_flags & IS_ALIAS != 0 {
                        w |= W::ALIAS_MATCHED
                    }
                    if p.entry_flags & OAZA_OMITTED != 0 {
                        w |= W::OAZA_OMITTED
                    }
                    if start > m.end {
                        w |= W::KYOTO_STREET_EXTRACTED
                    }
                    let mut add = |t, end, w| {
                        if self.parents.get(t as usize) == Some(&m.m) {
                            emit(TownCand {
                                muni: m,
                                t: Some(t),
                                end,
                                street: start,
                                w,
                            })
                        }
                    };
                    if p.entry_flags & CHOME_STEM == 0 {
                        if !valid(rest) {
                            w |= W::SUSPICIOUS_BOUNDARY
                        }
                        add(p.target_id, at, w);
                    } else if let Some(entries) = span(self.chomes, p.target_id, p.chome_count) {
                        let pos = at + usize::from(rest.starts_with(' '));
                        if let Some((n, size)) = number(s.rest(pos)) {
                            let mut end = pos + size;
                            if s.rest(end).starts_with("丁目") {
                                end += "丁目".len();
                                if !valid(s.rest(end)) {
                                    w |= W::SUSPICIOUS_BOUNDARY
                                }
                            } else {
                                if (standalone && len == 3)
                                    || !s.complete(end)
                                    || !(s.rest(end).is_empty() || skip(s.rest(end), true) > 0)
                                {
                                    return;
                                }
                                w |= W::CHOME_IMPLICIT_PARSED
                            }
                            for e in entries.iter().filter(|e| e.chome_num as u32 == n) {
                                add(e.town_idx, end, w)
                            }
                        }
                    }
                }
            },
        );
    }
    fn towns_for(&self, s: &Scan, m: MuniCand, mut emit: impl FnMut(TownCand)) {
        // First pass determines dominance without retaining discarded prefixes.
        // Reuse the small common case for front-coded keys. Overflow and
        // Kyoto street retries retain the original two-pass enumeration.
        let mut cache = ArrayVec::<TownCand, 8>::new();
        let mut replay = matches!(self.tt, TownIndex::Fc(_));
        let mut boundary = |start| {
            if start != m.end {
                replay = false
            }
            let (mut good, mut longest) = (false, 0);
            self.matches(s, m, start, |c| {
                if replay && cache.try_push(c).is_err() {
                    replay = false
                }
                if !c.w.contains(W::SUSPICIOUS_BOUNDARY) {
                    good = true;
                    if !c.w.contains(W::CHOME_IMPLICIT_PARSED) {
                        longest = longest.max(c.end)
                    }
                }
            });
            (good, longest)
        };
        let mut start = m.end;
        let mut best = boundary(start);
        if !best.0
            && self
                .names
                .get(m.m as usize)
                .is_some_and(|x| x.flags & HAS_KYOTO_TOORINA != 0)
        {
            let rest = s.rest(m.end);
            for (i, _) in rest.char_indices().rev() {
                if rest.get(..i).is_some_and(street) {
                    let next = m.end + i + usize::from(s.rest(m.end + i).starts_with(' '));
                    let test = boundary(next);
                    if test.0 {
                        start = next;
                        best = test;
                        break;
                    }
                }
            }
        }
        // A town ending at the scan limit may extend into unscanned input.
        // Suppress shorter prefixes too, leaving the municipality fallback.
        if best.0 && !s.complete(best.1) {
            return;
        }
        if !best.0 && starts(s.rest(m.end)) {
            if let Some(&t) = self.empty.get(m.m as usize).filter(|&&t| t != u32::MAX) {
                emit(TownCand {
                    t: Some(t),
                    ..m.alone()
                });
                return;
            }
        }
        // Second pass collects only survivors. Never prune on numeric depth.
        let collect = |c: TownCand| {
            if c.end < best.1 {
                // A numeric town suffix can also be the start of a parcel
                // number. A longer match splitting the digit run cannot
                // disambiguate it, even if only one parcel is registered.
                let split =
                    c.t.and_then(|t| self.flags.get(t as usize))
                        .is_some_and(|f| f & 1 == 0)
                        && s.rest(best.1).starts_with(|ch: char| ch.is_ascii_digit())
                        && s.text
                            .get(c.end..best.1)
                            .is_some_and(|tail| tail.bytes().all(|b| b.is_ascii_digit()));
                if !split {
                    return;
                }
            }
            emit(c)
        };
        if replay {
            cache.into_iter().for_each(collect)
        } else {
            self.matches(s, m, start, collect)
        }
    }
    fn merge_route(&self, s: &Scan, old: &mut TownCand, new: TownCand) {
        // Same municipality, town and end. Prefer the better resolved rank,
        // then the canonical spelling, with deterministic ties between routes.
        let tie = |c: TownCand| {
            (
                c.w.contains(W::ALIAS_MATCHED),
                c.w.bits(),
                c.street,
                c.muni.end,
            )
        };
        let better = if old.w == new.w {
            tie(new) < tie(*old)
        } else {
            let score = |c| self.resolve(s, c).as_ref().map(|a| (rank(a), tie(c)));
            score(new).is_some_and(|n| score(*old).is_none_or(|o| n < o))
        };
        if better {
            *old = new;
        }
    }
    fn search<'i>(&self, s: &Scan<'i>, out: &mut GeocodeResult<'i>) {
        let mut munis = Candidates::<MuniCand, 32>::new();
        let mut prefecture = None;
        let begin = s.text.len() - s.text.trim_start().len();
        self.mt.prefixes(1, s.rest(begin), |n, f, values| {
            if f & PREF_ONLY != 0 {
                prefecture = values.first().map(|&m| MuniCand {
                    m,
                    end: begin + n,
                    w: s.warnings,
                });
                return;
            }
            let mut w = s.warnings;
            if f & PREF_OMITTED != 0 {
                w |= W::PREF_INFERRED
            }
            if f & WARD_OMITTED != 0 {
                w |= W::WARD_INFERRED
            }
            if f & GUN_OMITTED != 0 {
                w |= W::GUN_OMITTED
            }
            let mut end = begin + n;
            if s.rest(end).starts_with(' ') {
                end += 1
            }
            // One terminal shares the match end and flags. Ward omission and
            // ward-only keys can repeat an ID, even in existing dictionaries.
            // Count it once before applying the municipality limit.
            let sorted = values.is_sorted();
            let mut previous = None;
            for (i, &m) in values.iter().enumerate() {
                if previous == Some(m)
                    || (!sorted && values.get(..i).is_some_and(|seen| seen.contains(&m)))
                {
                    continue;
                }
                previous = Some(m);
                if self.lg.get(m as usize).is_some() {
                    let candidate = MuniCand { m, end, w };
                    if munis.fixed.is_full() {
                        let score = |x: &MuniCand| self.resolve(s, x.alone()).as_ref().map(rank);
                        if let Some(worst) = munis.fixed.iter_mut().max_by_key(|x| score(x)) {
                            if score(&candidate) < score(worst) {
                                *worst = candidate
                            }
                        }
                        munis.overflow += 1
                    } else {
                        munis.push(candidate)
                    }
                }
            }
        });
        if munis.overflow > 0 {
            out.warnings |= munis.iter().fold(
                W::PREF_INFERRED | W::GUN_OMITTED | W::WARD_INFERRED,
                |w, m| w & m.w,
            );
            let mut candidates = Ranked::new();
            for a in munis.iter().filter_map(|m| self.resolve(s, m.alone())) {
                insert_ranked(&mut candidates, a);
            }
            out.status = GeocodeStatus::Ambiguous(AmbiguousDetail {
                reason: AmbiguityReason::MultipleMunicipalities,
                total_candidate_count: munis.len().try_into().unwrap_or(u16::MAX),
                raw_input: s.raw,
                candidates,
            });
            return;
        }
        let mut all = Towns::new();
        let eligible = || {
            munis.iter().copied().filter(|m| {
                // An explicit ward closes the city-only omission branch, including sibling wards.
                !(m.w.contains(W::WARD_INFERRED)
                    && munis
                        .iter()
                        .any(|v| v.end > m.end && !v.w.contains(W::WARD_INFERRED)))
            })
        };
        for m in eligible() {
            self.towns_for(s, m, |c| {
                if all.overflow != 0 {
                    return;
                }
                if let Some(old) = all.fixed.iter_mut().find(|b| b.key() == c.key()) {
                    self.merge_route(s, old, c);
                } else {
                    all.push(c);
                }
            });
            if all.overflow != 0 {
                break;
            }
        }
        if all.len() == 0 {
            for &m in munis.iter() {
                if !munis
                    .iter()
                    .any(|v| (v.m == m.m || m.w.contains(W::WARD_INFERRED)) && v.end > m.end)
                {
                    all.push(m.alone())
                }
            }
        }
        let Some(&first) = all.iter().next() else {
            if let Some(mut a) = prefecture.and_then(|m| self.resolve(s, m.alone())) {
                a.resolved.match_level = Prefecture;
                a.resolved.lg_code = 0;
                a.resolved.muni_idx = u16::MAX;
                out.status = GeocodeStatus::Resolved(a.resolved);
                out.warnings |= W::MUNI_NOT_FOUND
            }
            return;
        };
        if all.len() == 1 {
            if let Some(a) = self.resolve(s, first) {
                out.status = GeocodeStatus::Resolved(a.resolved);
                out.warnings = a.warnings
            }
            return;
        }
        let mut candidates = Ranked::new();
        let mut multiple_munis = false;
        let mut alias = false;
        let mut common = W::PREF_INFERRED | W::WARD_INFERRED | W::GUN_OMITTED | W::OAZA_OMITTED;
        let visit = |c: TownCand| {
            multiple_munis |= c.muni.m != first.muni.m;
            alias |= c.w.contains(W::ALIAS_MATCHED);
            common &= c.w;
            if let Some(a) = self.resolve(s, c) {
                insert_ranked(&mut candidates, a);
            }
        };
        let total_candidate_count = if all.overflow == 0 {
            all.iter().copied().for_each(visit);
            all.fixed.len() as u16
        } else {
            distinct_towns(
                |emit| {
                    for m in eligible() {
                        self.towns_for(s, m, &mut *emit);
                    }
                },
                |old, new| self.merge_route(s, old, new),
                visit,
            )
        };
        let reason = if multiple_munis {
            AmbiguityReason::MultipleMunicipalities
        } else if alias {
            AmbiguityReason::AliasCollision
        } else {
            AmbiguityReason::MultipleTowns
        };
        out.warnings |= common;
        out.status = GeocodeStatus::Ambiguous(AmbiguousDetail {
            reason,
            total_candidate_count,
            candidates,
            raw_input: s.raw,
        })
    }
    fn resolve<'i>(&self, s: &Scan<'i>, c: TownCand) -> Option<AmbiguousCandidate<'i>> {
        let m = c.muni.m as usize;
        let mut w = c.w;
        let mut a = ResolvedAddress {
            match_level: Municipality,
            address_system: AddressSystem::Unknown,
            pref_code: *self.pref.get(m)?,
            lg_code: *self.lg.get(m)?,
            muni_idx: c.muni.m,
            town_idx: c.t,
            machiaza_id: None,
            block_num: None,
            block_sub: None,
            rsdt_num: None,
            rsdt_sub: None,
            coord: None,
            coord_source: CoordSource::None,
            matched_raw: "",
            residual: "",
            street_prefix: if c.street > c.muni.end {
                s.raw
                    .get(s.pos(c.muni.end)..s.pos(c.street))
                    .map(str::trim_end)
            } else {
                None
            },
        };
        let mut end = c.end;
        if let Some(t) = c.t {
            let t = t as usize;
            let f = *self.flags.get(t)?;
            a.match_level = Town;
            a.machiaza_id = Some(MachiazaId(*self.ids.get(t)?));
            a.coord_source = source(f);
            if a.coord_source != CoordSource::None {
                a.coord = Some(CoordE7 {
                    lat_e7: self.coord(t)?.lat_e7,
                    lon_e7: self.coord(t)?.lon_e7,
                })
            }
            a.address_system = if f & 1 == 1 {
                AddressSystem::JukyoHyoji
            } else {
                AddressSystem::Chiban
            };
            if !self.lite {
                end += skip(s.rest(end), true);
                self.numbers(s, t, &mut end, &mut a, &mut w)
            }
            if a.coord.is_none() {
                w |= W::COORD_MISSING
            }
            if a.coord_source == CoordSource::IsjSupplement {
                w |= W::COORD_SUPPLEMENTED
            }
        }
        let p = s.pos(end);
        // A connector skipped after a match is a gap. Never trim the
        // registered name itself (e.g. a terminal prolonged sound mark).
        let matched = if end > c.end {
            c.end
                + s.text
                    .get(c.end..end)?
                    .trim_end_matches(|ch| separator(ch) || ch == '之')
                    .len()
        } else {
            s.text.get(..end)?.trim_end_matches(' ').len()
        };
        a.matched_raw = s.raw.get(..s.pos(matched))?;
        a.residual = s.raw.get(p..)?;
        Some(AmbiguousCandidate {
            resolved: a,
            warnings: w,
        })
    }
    fn numbers(&self, s: &Scan, t: usize, end: &mut usize, a: &mut ResolvedAddress, w: &mut W) {
        let read = |pos: usize| {
            let rest = s.rest(pos);
            let (n, len) = number(rest)?;
            let next = pos + len;
            if !s.complete(next) {
                return None;
            }
            if !rest.starts_with(|c: char| c.is_ascii_digit())
                && !s.rest(next).is_empty()
                && skip(s.rest(next), false) == 0
            {
                return None;
            }
            Some((n, next))
        };
        if !starts(s.rest(*end)) {
            return;
        }
        let Some((main, mut next)) = read(*end) else {
            *w |= W::BLOCK_NOT_FOUND;
            return;
        };
        let building = |pos| {
            let rest = s.rest(pos);
            // A cut-off 号 may still be 号室. Keep the preceding number in the residual.
            let truncated = s.warnings.contains(W::SCAN_TRUNCATED) && !rest.is_empty();
            [
                "号室", "号館", "番館", "号棟", "番棟", "番街", "階", "棟", "室", "丁目",
            ]
            .iter()
            .any(|suffix| rest.starts_with(suffix) || (truncated && suffix.starts_with(rest)))
                || rest.starts_with(|c: char| {
                    c.is_ascii_alphabetic() || matches!(c,'ァ'..='ヿ'|'ｦ'..='ﾟ') && !separator(c)
                })
        };
        if building(next) {
            *w |= W::SUSPICIOUS_BOUNDARY | W::TRAILING_NUMERIC_RESIDUAL;
            return;
        }
        let mut sub = 0u16;
        let mut after = next + skip(s.rest(next), false);
        let mut separate = s.rest(next).starts_with([' ', '号'])
            || read(after).is_some_and(|(_, p)| {
                building(p)
                    || (a.address_system == AddressSystem::JukyoHyoji
                        && s.rest(p).starts_with('番'))
            });
        if a.address_system == AddressSystem::Chiban
            && after > next
            && starts(s.rest(after))
            && separate
        {
            *w |= W::TRAILING_NUMERIC_RESIDUAL;
            // The first key at or above (main, 0) may be a registered branch.
            // Only consume the main number if this town actually contains it.
            let key = u64::from(main) << 16;
            let first = range(self.blocks, t)
                .and_then(|r| self.bk.get(r))
                .and_then(|keys| keys.get(keys.partition_point(|&k| k < key)));
            if first != Some(&key) {
                *w |= W::BLOCK_NOT_FOUND;
                if first.is_some_and(|&k| k >> 16 == u64::from(main)) {
                    *end = after;
                }
                return;
            }
        }
        if a.address_system == AddressSystem::Chiban
            && after > next
            && starts(s.rest(after))
            && !separate
        {
            let Some((b, p)) = read(after).and_then(|(n, p)| Some((u16::try_from(n).ok()?, p)))
            else {
                *w |= W::BLOCK_NOT_FOUND;
                return;
            };
            sub = b;
            next = p;
            after = next + skip(s.rest(next), false)
        }
        let key = (u64::from(main) << 16) | u64::from(sub);
        let mut block = find(self.bk, self.blocks, t, key);
        let residence = |b, pos| {
            let (n, p) = read(pos).filter(|(n, _)| *n < 1 << 20)?;
            // A registered main number takes precedence over a possible room suffix.
            if let Some(i) = find(self.rk, self.addresses, b, n << 12) {
                return Some((i, n, None, p));
            }
            let step = skip(s.rest(p), false);
            if step == 0 || s.rest(p).starts_with(['号', ' ']) {
                return None;
            }
            let (branch, end_sub) =
                read(p + step).filter(|(v, end)| *v > 0 && *v < 4096 && !building(*end))?;
            let i = find(self.rk, self.addresses, b, (n << 12) | branch)?;
            Some((i, n, Some(branch as u16), end_sub))
        };
        // A-B can be either block A, residence B or a registered block A-B.
        // Explicit 番 and 号 delimit the block and residence respectively.
        let mut selected = None;
        if a.address_system == AddressSystem::JukyoHyoji
            && after > next
            && !s.rest(next).starts_with([' ', '号', '番'])
        {
            let branched = read(after).and_then(|(n, p)| {
                let branch = u16::try_from(n).ok()?;
                if branch == 0 || building(p) || s.rest(p).starts_with('号') {
                    return None;
                }
                let i = find(self.bk, self.blocks, t, key | u64::from(branch))?;
                Some((i, branch, p))
            });
            if let Some((i, branch, p)) = branched {
                if !separate {
                    selected = block.and_then(|b| residence(b, after));
                }
                if selected.is_some() {
                    *w |= W::BLOCK_INTERPRETATION_CONFLICT;
                } else {
                    block = Some(i);
                    sub = branch;
                    next = p;
                    after = p + skip(s.rest(p), false);
                    separate = s.rest(p).starts_with(' ')
                        || read(after)
                            .is_some_and(|(_, end)| building(end) || s.rest(end).starts_with('番'));
                }
            }
        }
        let Some(b) = block else {
            *w |= W::BLOCK_NOT_FOUND;
            return;
        };
        a.match_level = Block;
        a.block_num = Some(main);
        a.block_sub = (sub != 0).then_some(sub);
        self.point(a, b, self.bf, self.by, self.bx, 10);
        *end = after;
        if after == next || !starts(s.rest(after)) {
            return;
        }
        if a.address_system != AddressSystem::JukyoHyoji || separate {
            *w |= W::TRAILING_NUMERIC_RESIDUAL;
            return;
        }
        let Some((i, n, branch, p)) = selected.or_else(|| residence(b, after)) else {
            *w |= W::RSDT_NOT_FOUND;
            return;
        };
        a.rsdt_sub = branch;
        a.match_level = Rsdt;
        a.rsdt_num = Some(n);
        self.point(a, i, self.rf, self.ry, self.rx, 1);
        *end = p + skip(s.rest(p), false);
        if s.rest(*end).starts_with(' ') {
            *end += 1
        }
        if starts(s.rest(*end)) {
            *w |= W::TRAILING_NUMERIC_RESIDUAL
        }
    }
    fn point(
        &self,
        a: &mut ResolvedAddress,
        i: usize,
        flags: &[u8],
        y: &[i16],
        x: &[i16],
        scale: i32,
    ) {
        let f = flags.get(i).copied().unwrap_or(0);
        a.coord_source = source(f);
        a.coord = (|| {
            let p = if f & 1 != 0 {
                CoordE7 {
                    lat_e7: 0,
                    lon_e7: 0,
                }
            } else {
                a.coord?
            };
            decode_coord_e7(
                p.lat_e7,
                p.lon_e7,
                f,
                *y.get(i)?,
                *x.get(i)?,
                scale,
                self.overflow,
            )
        })();
    }
}

#[cfg(test)]
mod tests {
    use super::{MuniCand, TownCand, TownKey, W, distinct_towns};

    fn town((m, t, end): TownKey) -> TownCand {
        TownCand {
            t,
            end,
            ..MuniCand {
                m,
                end: 0,
                w: W::empty(),
            }
            .alone()
        }
    }

    #[test]
    fn route_preference_uses_rank_then_canonical_spelling_in_either_order() {
        let bytes = jgeocode_builder::build("../../eval/fixtures/mini_dict")
            .unwrap()
            .bytes;
        let dict = super::Dict::open_verified(&bytes).unwrap();
        let view = dict.view().unwrap();
        let scan = super::Scan::new("");
        let alias = TownCand {
            w: W::ALIAS_MATCHED,
            ..town((0, None, 0))
        };
        for (flags, expected) in [
            (W::OAZA_OMITTED, W::OAZA_OMITTED),
            (W::SUSPICIOUS_BOUNDARY, W::ALIAS_MATCHED),
        ] {
            let canonical = TownCand { w: flags, ..alias };
            for (mut first, second) in [(canonical, alias), (alias, canonical)] {
                view.merge_route(&scan, &mut first, second);
                assert_eq!(first.w, expected);
            }
        }
    }

    #[test]
    fn distinct_towns_ignore_order_and_repeated_evictions() {
        for n in [3, 64, 65, 128, 129] {
            let mut keys: Vec<_> = (0..n)
                .map(|i| ((i % 2) as u16, Some((i / 4) as u32), i / 2 % 2))
                .collect();
            for _ in 0..3 {
                assert_eq!(
                    distinct_towns(
                        |visit| {
                            for &key in keys.iter().chain(keys.iter().rev()) {
                                visit(town(key));
                            }
                        },
                        |_, _| {},
                        |_| {}
                    ),
                    n as u16
                );
                keys.reverse();
                keys.rotate_left(n / 3);
            }
        }
    }

    #[test]
    fn distinct_towns_saturate_at_u16_max() {
        let mut passes = 0;
        let mut last = None;
        let count = distinct_towns(
            |visit| {
                passes += 1;
                for i in 0..=u16::MAX {
                    visit(town((0, Some(u32::from(i)), 1)));
                }
                visit(town((1, Some(0), 1)));
            },
            |_, _| {},
            |c| last = Some(c.key()),
        );
        assert_eq!(last, Some((1, Some(0), 1)));
        assert_eq!(count, u16::MAX);
        assert_eq!(passes, 1025);
    }
}
