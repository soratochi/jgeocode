mod forward;
mod normalize;
#[cfg(feature = "reverse")]
mod reverse;
mod spatial;
mod types;
use HeaderError::*;
use SectionKind::*;
pub use arrayvec::ArrayVec;
pub use forward::MAX_AMBIGUOUS_CANDIDATES;
pub use jgeocode_format::HeaderError;
use jgeocode_format::*;
pub use normalize::MAX_ADDR_SCAN_BYTES;
pub use types::*;

enum Storage<'a> {
    Borrowed(&'a [u8]),
    Aligned(Vec<u64>, usize),
    #[cfg(feature = "mmap")]
    Mapped(memmap2::Mmap),
}
struct Indexed<'a> {
    storage: Storage<'a>,
    sections: [Option<SectionEntry>; TrieTownFC as usize + 1],
}
type Parsed<'a> = Result<View<'a>, HeaderError>;
// Keep backing storage stable and drop the borrowed view first.
self_cell::self_cell!(
    struct Cached<'a> {
        owner: Indexed<'a>,
        #[covariant]
        dependent: Parsed,
    }
);
pub struct Dict<'a> {
    cached: Cached<'a>,
    header: FileHeader,
}
impl<'a> Dict<'a> {
    pub fn from_bytes(data: &'a [u8]) -> Result<Self, HeaderError> {
        Self::open(data)
    }
    pub fn open(data: &'a [u8]) -> Result<Self, HeaderError> {
        Self::load(data, false)
    }
    pub fn open_verified(data: &'a [u8]) -> Result<Self, HeaderError> {
        Self::load(data, true)
    }
    fn load(data: &'a [u8], verified: bool) -> Result<Self, HeaderError> {
        let storage = if data.as_ptr().align_offset(8) == 0 {
            Storage::Borrowed(data)
        } else {
            let mut v = vec![0u64; data.len().div_ceil(8)];
            bytemuck::cast_slice_mut(&mut v)[..data.len()].copy_from_slice(data);
            Storage::Aligned(v, data.len())
        };
        Self::prepare(storage, verified)
    }
    fn prepare(storage: Storage<'a>, verified: bool) -> Result<Self, HeaderError> {
        let (header, dir) = inspect(storage.bytes(), verified)?;
        let mut sections = [None; TrieTownFC as usize + 1];
        for entry in dir {
            if let Some(slot) = sections.get_mut(entry.section_id as usize) {
                if slot.replace(*entry).is_some() {
                    return Err(InvalidIndex);
                }
            }
        }
        let present = |k: SectionKind| sections.get(k as usize).is_some_and(Option::is_some);
        let flags = ProfileFlags::from_bits_retain(header.profile_flags);
        if !flags.matches_sections(present) {
            return Err(InvalidIndex);
        }
        let cached = Cached::new(Indexed { storage, sections }, |owner| owner.view());
        let dict = Self { cached, header };
        if flags.contains(ProfileFlags::HAS_REV)
            && dict.cached.borrow_owner().optional(TownLatIndex)?.is_some()
        {
            let v = dict.view()?;
            v.spatial.as_ref().ok_or(Bounds)?.check_latitude(v)?;
        }
        if verified || header.format_major == 2 {
            dict.verify_columns()?;
            let view = dict.view()?;
            if header.profile_flags & ProfileFlags::HAS_REV.bits() == 0
                && view.rev.iter().any(|&x| x != 0)
            {
                return Err(InvalidIndex);
            }
            view.verify()?;
            if flags.contains(ProfileFlags::HAS_REV) {
                view.spatial.as_ref().ok_or(Bounds)?.verify(view)?;
            }
            dict.metadata()?;
        }
        Ok(dict)
    }
    /// # Safety
    /// The file must remain immutable and must not be truncated for the mapping's lifetime.
    #[cfg(feature = "mmap")]
    pub unsafe fn open_mmap(path: impl AsRef<std::path::Path>) -> std::io::Result<Dict<'static>> {
        let file = std::fs::File::open(path)?;
        // SAFETY: caller guarantees an immutable backing file throughout the mapping.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Dict::prepare(Storage::Mapped(map), false)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }
    fn verify_columns(&self) -> Result<(), HeaderError> {
        let compact = self.header.format_major == 2;
        for (k, widths) in [
            (TrieMuni, &[8, 8, 2][..]),
            (TrieTown, &[8, 8, 8]),
            (MuniTable, &[4, 1, 8, 4, 4, 4, 4]),
            (
                TownSoA,
                if compact {
                    &[2, 4, 8, 4, 4, 1, 4, 4][..]
                } else {
                    &[2, 4, 8, 4, 4, 1, 4]
                },
            ),
            (BlockSoA, &[8, 2, 2, 1, 4]),
            (RsdtSoA, &[4, 2, 2, 1]),
            (GridL1, if compact { &[2, 4][..] } else { &[4] }),
            (GridL2, if compact { &[2, 4][..] } else { &[4] }),
            (
                BoundaryGeom,
                if compact { &[4, 1][..] } else { &[8, 12, 8, 4] },
            ),
            (RevPoints, &[16, 24, 16]),
        ] {
            if compact && k == TrieTown {
                continue;
            }
            if k as u16 >= BlockSoA as u16
                && self
                    .cached
                    .borrow_owner()
                    .sections
                    .get(k as usize)
                    .is_none_or(Option::is_none)
            {
                continue;
            }
            let bytes = self.section(k)?;
            let h: &SubHeader =
                bytemuck::try_from_bytes(bytes.get(..64).ok_or(Bounds)?).map_err(|_| Alignment)?;
            let mut spans = Vec::new();
            for ((&off, &n), &width) in h.offsets.iter().zip(&h.counts).zip(widths) {
                if n == 0 {
                    continue;
                }
                let start = off as usize;
                let end = start
                    .checked_add((n as usize).checked_mul(width).ok_or(Bounds)?)
                    .ok_or(Bounds)?;
                if end > bytes.len() || spans.iter().any(|&(a, b)| a < end && start < b) {
                    return Err(Bounds);
                }
                spans.push((start, end))
            }
        }
        Ok(())
    }
    pub fn header(&self) -> &FileHeader {
        &self.header
    }
    pub fn section(&self, k: SectionKind) -> Result<&[u8], HeaderError> {
        self.cached.borrow_owner().section(k)
    }
    fn view(&self) -> Result<&View<'_>, HeaderError> {
        self.cached.borrow_dependent().as_ref().map_err(|e| *e)
    }
}
impl Indexed<'_> {
    fn section(&self, k: SectionKind) -> Result<&[u8], HeaderError> {
        let data = self.storage.bytes();
        let e = self.sections[k as usize].ok_or(Bounds)?;
        if e.codec != 0 {
            return Err(Unsupported);
        }
        data.get(e.offset as usize..(e.offset + e.stored_len) as usize)
            .ok_or(Bounds)
    }
}
impl Dict<'_> {
    pub fn metadata(&self) -> Result<&str, HeaderError> {
        std::str::from_utf8(self.section(Metadata)?).map_err(|_| InvalidIndex)
    }
    pub fn municipality_name(&self, i: u16) -> Option<&str> {
        let v = self.view().ok()?;
        v.name(*v.names.get(i as usize)?)
    }
    pub fn town_name(&self, i: u32) -> Option<&str> {
        let v = self.view().ok()?;
        v.name(*v.tn.get(i as usize)?)
    }
}
impl Indexed<'_> {
    fn optional(&self, k: SectionKind) -> Result<Option<&[u8]>, HeaderError> {
        self.sections
            .get(k as usize)
            .ok_or(Bounds)?
            .map(|_| self.section(k))
            .transpose()
    }
    fn view(&self) -> Result<View<'_>, HeaderError> {
        let get = |k| self.section(k);
        let muni = get(MuniTable)?;
        let town = get(TownSoA)?;
        let block = self.optional(BlockSoA)?;
        let rsdt = self.optional(RsdtSoA)?;
        Ok(View {
            lite: block.is_none(),
            spatial: spatial::Spatial::read(self)?,
            pool: get(StringPool)?,
            mt: Trie::read(get(TrieMuni)?)?,
            tt: if let Some(fc) = self.optional(TrieTownFC)? {
                TownIndex::Fc(compact::Front::read(fc, column::<u32>(muni, 0)?.len())?)
            } else {
                TownIndex::Da(Trie::read(get(TrieTown)?)?)
            },
            rank: if self.optional(TrieTownFC)?.is_some() {
                Some(column(town, 7)?)
            } else {
                None
            },
            chomes: bytemuck::try_cast_slice(get(ChomeTable)?).map_err(|_| Alignment)?,
            overflow: match self.optional(CoordOverflow)? {
                Some(data) => bytemuck::try_cast_slice(data).map_err(|_| Alignment)?,
                None => &[],
            },
            lg: column(muni, 0)?,
            pref: column(muni, 1)?,
            names: column(muni, 2)?,
            roots: column(muni, 3)?,
            empty: column(muni, 4)?,
            towns: column(muni, 5)?,
            rev: column(muni, 6)?,
            parents: column(town, 0)?,
            ids: column(town, 1)?,
            tn: column(town, 2)?,
            lat: column(town, 3)?,
            lon: column(town, 4)?,
            flags: column(town, 5)?,
            blocks: column(town, 6)?,
            bk: block
                .map(|data| column(data, 0))
                .transpose()?
                .unwrap_or(&[]),
            by: block
                .map(|data| column(data, 1))
                .transpose()?
                .unwrap_or(&[]),
            bx: block
                .map(|data| column(data, 2))
                .transpose()?
                .unwrap_or(&[]),
            bf: block
                .map(|data| column(data, 3))
                .transpose()?
                .unwrap_or(&[]),
            addresses: block
                .map(|data| column(data, 4))
                .transpose()?
                .unwrap_or(&[0]),
            rk: rsdt.map(|data| column(data, 0)).transpose()?.unwrap_or(&[]),
            ry: rsdt.map(|data| column(data, 1)).transpose()?.unwrap_or(&[]),
            rx: rsdt.map(|data| column(data, 2)).transpose()?.unwrap_or(&[]),
            rf: rsdt.map(|data| column(data, 3)).transpose()?.unwrap_or(&[]),
        })
    }
}
impl Dict<'_> {
    pub fn reverse(&self, lat: f64, lon: f64, o: ReverseOptions) -> ReverseResult {
        self.try_reverse(lat, lon, o).unwrap_or(ReverseResult {
            status: ReverseStatus::Unsupported,
            warnings: ReverseWarningFlags::NONE,
        })
    }
    #[cfg(not(feature = "reverse"))]
    pub fn try_reverse(
        &self,
        _: f64,
        _: f64,
        _: ReverseOptions,
    ) -> Result<ReverseResult, HeaderError> {
        Ok(ReverseResult {
            status: ReverseStatus::FeatureDisabled,
            warnings: ReverseWarningFlags::NONE,
        })
    }
}
impl Storage<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Borrowed(d) => d,
            Self::Aligned(v, n) => bytemuck::cast_slice(v).get(..*n).unwrap_or_default(),
            #[cfg(feature = "mmap")]
            Self::Mapped(m) => m,
        }
    }
}
enum TownIndex<'a> {
    Da(Trie<'a, TownPosting>),
    Fc(compact::Front<'a>),
}
impl TownIndex<'_> {
    fn prefixes(&self, root: u32, s: &str, mut visit: impl FnMut(usize, &TownPosting)) {
        if root == 0 {
            return;
        }
        match self {
            Self::Da(t) => t.prefixes(root, s, |l, _, items| {
                for p in items {
                    visit(l, p)
                }
            }),
            // The complete immutable FC stream has already passed validation.
            Self::Fc(t) => {
                let _ = t.prefixes(root as usize - 1, s, visit);
            }
        }
    }
    fn validate(
        &self,
        roots: &[u32],
        mut f: impl FnMut(usize, &TownPosting) -> Result<(), HeaderError>,
    ) -> Result<(), HeaderError> {
        match self {
            Self::Da(t) => verify_trie(t, roots, |m, _, p| f(m, p)),
            Self::Fc(t) => t.validate(roots, f),
        }
    }
}
struct View<'a> {
    lite: bool,
    spatial: Option<spatial::Spatial<'a>>,
    pool: &'a [u8],
    mt: Trie<'a, u16>,
    tt: TownIndex<'a>,
    rank: Option<&'a [u32]>,
    chomes: &'a [ChomeEntry],
    overflow: &'a [CoordE7],
    lg: &'a [u32],
    pref: &'a [u8],
    names: &'a [StrSpan],
    roots: &'a [u32],
    empty: &'a [u32],
    towns: &'a [u32],
    rev: &'a [u32],
    parents: &'a [u16],
    ids: &'a [u32],
    tn: &'a [StrSpan],
    lat: &'a [i32],
    lon: &'a [i32],
    flags: &'a [u8],
    blocks: &'a [u32],
    bk: &'a [u64],
    by: &'a [i16],
    bx: &'a [i16],
    bf: &'a [u8],
    addresses: &'a [u32],
    rk: &'a [u32],
    ry: &'a [i16],
    rx: &'a [i16],
    rf: &'a [u8],
}
fn span<T>(s: &[T], start: u32, len: u16) -> Option<&[T]> {
    let i = start as usize;
    s.get(i..i.checked_add(len as usize)?)
}
fn range(o: &[u32], i: usize) -> Option<std::ops::Range<usize>> {
    Some(*o.get(i)? as usize..*o.get(i.checked_add(1)?)? as usize)
}
// CSR offsets are nondecreasing (empty child ranges are valid).
// Keys inside each parent's range must be strictly increasing.
fn csr<T: Ord>(offsets: &[u32], keys: &[T]) -> bool {
    offsets.first() == Some(&0)
        && offsets.last().copied().map(|x| x as usize) == Some(keys.len())
        && offsets.windows(2).all(|p| {
            keys.get(p[0] as usize..p[1] as usize)
                .is_some_and(|s| s.windows(2).all(|k| k[0] < k[1]))
        })
}
// Follow check links to a declared root. Bound the walk by the maximum key length.
fn verify_trie<T>(
    t: &Trie<T>,
    roots: &[u32],
    mut visit: impl FnMut(usize, u16, &T) -> Result<(), HeaderError>,
) -> Result<(), HeaderError> {
    let mut owners = vec![None; t.nodes.len()];
    for (owner, &root) in roots.iter().enumerate() {
        if root == 0 {
            continue;
        }
        let i = root as usize;
        let node = t.nodes.get(i).ok_or(InvalidIndex)?;
        if node.check != ROOT_MARKER || node.base <= 0 || owners[i].replace(owner).is_some() {
            return Err(InvalidIndex);
        }
    }
    let mut used = vec![false; t.slices.len()];
    let mut values = vec![false; t.values.len()];
    for (i, n) in t.nodes.iter().enumerate() {
        if n.check == u32::MAX && n.base == 0 {
            continue;
        }
        if i == 0 || n.base == 0 {
            return Err(InvalidIndex);
        }
        let mut j = i;
        let mut depth = 0;
        while owners[j].is_none() {
            let node = &t.nodes[j];
            let p = node.check as usize;
            let parent = t.nodes.get(p).ok_or(InvalidIndex)?;
            if parent.base <= 0 || depth > MAX_ADDR_SCAN_BYTES {
                return Err(InvalidIndex);
            }
            let delta = j.checked_sub(parent.base as usize).ok_or(InvalidIndex)?;
            if delta > 255 || (node.base < 0) != (delta == 0) {
                return Err(InvalidIndex);
            }
            j = p;
            depth += 1
        }
        if n.base < 0 {
            let idx = (!n.base) as usize;
            let p = t.slices.get(idx).ok_or(InvalidIndex)?;
            if depth < 2 || p.count == 0 || used[idx] {
                return Err(InvalidIndex);
            }
            used[idx] = true;
            for (k, v) in span(t.values, p.offset, p.count)
                .ok_or(InvalidIndex)?
                .iter()
                .enumerate()
            {
                let mark = &mut values[p.offset as usize + k];
                if *mark {
                    return Err(InvalidIndex);
                }
                *mark = true;
                visit(owners[j].ok_or(InvalidIndex)?, p.flags, v)?
            }
        }
    }
    if used.iter().chain(&values).any(|x| !*x) {
        return Err(InvalidIndex);
    }
    Ok(())
}
fn checked_point(c: CoordE7) -> Result<CoordE7, HeaderError> {
    if !(200000000..=460000000).contains(&c.lat_e7)
        || !(1220000000..=1540000000).contains(&c.lon_e7)
    {
        return Err(InvalidIndex);
    }
    Ok(c)
}
fn child(
    p: Option<CoordE7>,
    f: u8,
    y: i16,
    x: i16,
    scale: i32,
    table: &[CoordE7],
) -> Result<Option<CoordE7>, HeaderError> {
    match (f & 14) >> 1 {
        0 if f & 1 == 0 && x == 0 && y == 0 => return Ok(None),
        1..=5 if p.is_some() || f & 1 != 0 => {}
        _ => return Err(InvalidIndex),
    }
    let p = p.unwrap_or(CoordE7 {
        lat_e7: 0,
        lon_e7: 0,
    });
    checked_point(decode_coord_e7(p.lat_e7, p.lon_e7, f, y, x, scale, table).ok_or(InvalidIndex)?)
        .map(Some)
}
impl<'a> View<'a> {
    fn name(&self, s: StrSpan) -> Option<&'a str> {
        std::str::from_utf8(span(self.pool, s.offset, s.len)?).ok()
    }
    fn coord(&self, i: usize) -> Option<CoordE7> {
        let j = match self.rank {
            Some(r) => {
                if self.flags.get(i)? & 14 == 0 {
                    return Some(CoordE7 {
                        lat_e7: 0,
                        lon_e7: 0,
                    });
                }
                compact::rank(r, i)?
            }
            None => i,
        };
        Some(CoordE7 {
            lat_e7: *self.lat.get(j)?,
            lon_e7: *self.lon.get(j)?,
        })
    }
    fn verify(&self) -> Result<(), HeaderError> {
        let count = if let Some(r) = self.rank {
            compact::check_rank(r, self.flags.len(), |i| self.flags[i] & 14 != 0)?
        } else {
            self.parents.len()
        };
        if self.pref.len() != self.lg.len()
            || self.names.len() != self.lg.len()
            || self.roots.len() != self.lg.len()
            || self.empty.len() != self.lg.len()
            || self.towns.len() != self.lg.len() + 1
            || self.rev.len() != self.lg.len() + 1
            || self.ids.len() != self.parents.len()
            || self.tn.len() != self.parents.len()
            || self.lat.len() != count
            || self.lon.len() != count
            || self.flags.len() != self.parents.len()
            || self.blocks.len() != self.parents.len() + 1
            || self.by.len() != self.bk.len()
            || self.bx.len() != self.bk.len()
            || self.bf.len() != self.bk.len()
            || self.addresses.len() != self.bk.len() + 1
            || self.ry.len() != self.rk.len()
            || self.rx.len() != self.rk.len()
            || self.rf.len() != self.rk.len()
            || !csr(self.towns, self.ids)
            || !csr(self.blocks, self.bk)
            || !csr(self.addresses, self.rk)
        {
            return Err(InvalidCsr);
        }
        let mut seen_m = vec![false; self.lg.len()];
        verify_trie(&self.mt, &[1], |_, flags, &m| {
            let seen = seen_m.get_mut(m as usize).ok_or(InvalidIndex)?;
            if flags & PREF_ONLY == 0 {
                *seen = true
            }
            Ok(())
        })?;
        if seen_m.contains(&false) || self.rev.first() != Some(&0) || !self.rev.is_sorted() {
            return Err(InvalidIndex);
        }
        let mut seen = vec![false; self.ids.len()];
        let mut chomes = vec![false; self.chomes.len()];
        self.tt.validate(self.roots, |m, p| {
            let mut mark = |t: u32| -> Result<(), HeaderError> {
                let i = t as usize;
                if self.parents.get(i).copied().map(usize::from) != Some(m) || self.ids[i] == 0 {
                    return Err(InvalidIndex);
                }
                seen[i] = true;
                Ok(())
            };
            if p.entry_flags & CHOME_STEM != 0 {
                let entries = span(self.chomes, p.target_id, p.chome_count).ok_or(InvalidIndex)?;
                if entries.is_empty() || !entries.is_sorted_by_key(|e| e.chome_num) {
                    return Err(InvalidIndex);
                }
                for (k, e) in entries.iter().enumerate() {
                    chomes[p.target_id as usize + k] = true;
                    mark(e.town_idx)?
                }
            } else {
                mark(p.target_id)?
            }
            Ok(())
        })?;
        if chomes.contains(&false) {
            return Err(InvalidIndex);
        }
        for (i, &lg) in self.lg.iter().enumerate() {
            let r = range(self.towns, i).ok_or(InvalidCsr)?;
            let root = self.roots[i] as usize;
            if !validate_lg_code(lg)
                || self.pref[i] as u32 != lg / 10000
                || self.name(self.names[i]).is_none()
                || (root != 0) != self.ids[r.clone()].iter().any(|&id| id != 0)
                || (self.empty[i] != u32::MAX
                    && (!r.contains(&(self.empty[i] as usize))
                        || self.ids[self.empty[i] as usize] != 0))
                || self.parents[r].iter().any(|&p| p as usize != i)
            {
                return Err(InvalidIndex);
            }
        }
        for (i, &id) in self.ids.iter().enumerate() {
            if self.name(self.tn[i]).is_none()
                || id > 9999999
                || if id == 0 {
                    self.empty[self.parents[i] as usize] as usize != i
                } else {
                    !seen[i]
                }
            {
                return Err(InvalidIndex);
            }
            let coord = self.coord(i).ok_or(Bounds)?;
            let town = match (self.flags[i] & 14) >> 1 {
                0 if coord.lat_e7 == 0 && coord.lon_e7 == 0 => None,
                1..=5 => Some(checked_point(CoordE7 {
                    lat_e7: coord.lat_e7,
                    lon_e7: coord.lon_e7,
                })?),
                _ => return Err(InvalidIndex),
            };
            for b in range(self.blocks, i).ok_or(InvalidCsr)? {
                let block = child(town, self.bf[b], self.by[b], self.bx[b], 10, self.overflow)?;
                for r in range(self.addresses, b).ok_or(InvalidCsr)? {
                    child(block, self.rf[r], self.ry[r], self.rx[r], 1, self.overflow)?;
                }
            }
        }
        Ok(())
    }
}
#[test]
fn csr_rules() {
    assert!(csr(&[0, 2, 2, 3], &[1, 2, 1]));
    assert!(!csr(&[0, 2, 1, 3], &[1, 2, 3]));
    assert!(!csr(&[0, 2], &[1, 1]));
    assert!(!csr(&[0, 1], &[1, 2]));
}
