//! JGPK v2, compact only. Fixed 64-byte header, then sorted descriptors
//! (ID, dependency bitmask, transformed size, frame size, raw CRC32).
//! All integers LE u32. Raw prefix and inter-section gaps precede the frames.
//! The final header word covers both header and descriptors.
use super::*;
use jgeocode_format::{
    SectionKind,
    SectionKind::*,
    column_bytes,
    compact::{emit, var, word},
};
mod arcs;
mod names;
const MAX: usize = 192 << 20;
const FRAME: usize = 96 << 20;
const BAD: &str = "invalid JGPK v2";
type B = Vec<u8>;
// Section transforms can also receive byte-aligned scratch buffers.
fn typed<T: bytemuck::Pod>(b: &[u8]) -> Result<std::borrow::Cow<'_, [T]>> {
    if let Ok(v) = bytemuck::try_cast_slice(b) {
        return Ok(std::borrow::Cow::Borrowed(v));
    }
    let width = size_of::<T>();
    require(width != 0 && b.len() % width == 0)?;
    Ok(std::borrow::Cow::Owned(
        b.chunks_exact(width)
            .map(bytemuck::pod_read_unaligned)
            .collect(),
    ))
}
fn column<T: bytemuck::Pod>(b: &[u8], i: usize) -> Result<std::borrow::Cow<'_, [T]>> {
    typed(column_bytes::<T>(b, i)?)
}
fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (h, t) = b.split_at_checked(n).ok_or(BAD)?;
    *b = t;
    Ok(h)
}
fn write(b: &mut B, n: usize) {
    b.extend((n as u32).to_le_bytes())
}
fn join(cols: Vec<B>) -> B {
    let mut b = B::new();
    for c in &cols {
        write(&mut b, c.len())
    }
    for c in cols {
        b.extend(c)
    }
    b
}
struct Columns<'a>(Vec<&'a [u8]>);
impl<'a> Columns<'a> {
    fn new(mut b: &'a [u8], n: usize) -> Result<Self> {
        let h = take(&mut b, n * 4)?;
        let mut v = vec![];
        for i in 0..n {
            v.push(take(&mut b, word(h, i * 4)?)?)
        }
        require(b.is_empty())?;
        Ok(Self(v))
    }
    fn v(&mut self, i: usize) -> Result<usize> {
        let mut p = 0;
        let n = var(self.0[i], &mut p)?;
        take(&mut self.0[i], p)?;
        Ok(n as usize)
    }
    fn byte(&mut self, i: usize) -> Result<i32> {
        Ok(i32::from(take(&mut self.0[i], 1)?[0]))
    }
    fn finish(self) -> Result<()> {
        require(self.0.iter().all(|x| x.is_empty()))
    }
}
fn zz(n: i32) -> usize {
    ((n << 1) ^ (n >> 31)) as u32 as usize
}
fn un(n: usize) -> i32 {
    (n >> 1) as i32 ^ -((n & 1) as i32)
}
fn dep(id: u16) -> u32 {
    if id == TrieTownFC as u16 {
        (1 << MuniTable as u16)
            | (1 << StringPool as u16)
            | (1 << TownSoA as u16)
            | (1 << ChomeTable as u16)
    } else if id == BoundaryGeom as u16 {
        (1 << GridL1 as u16) | (1 << GridL2 as u16)
    } else {
        0
    }
}
struct Raw<'a> {
    data: &'a [u8],
    dir: &'a [SectionEntry],
}
impl<'a> Raw<'a> {
    fn section(&self, k: SectionKind) -> Result<&'a [u8]> {
        let e = self
            .dir
            .iter()
            .find(|e| e.section_id == k as u16)
            .ok_or(BAD)?;
        Ok(&self.data[range(e)])
    }
}
fn range(e: &SectionEntry) -> std::ops::Range<usize> {
    e.offset as usize..(e.offset + e.raw_len) as usize
}
// Preserve subheaders and padding. Rank pairs are redundant. Each limb is
// transposed independently so that unrelated high bytes cluster together.
fn lanes(b: &mut [u8], id: u16, encode: bool) -> Result<()> {
    let town = id == TownSoA as u16;
    let trie = id == TrieMuni as u16;
    let fields: &[usize] = if trie {
        &[8, 8]
    } else if town {
        &[2, 4, 8, 4, 4, 1, 4, 4]
    } else {
        &[2, 4]
    };
    let mut end = 64;
    for (i, &width) in fields.iter().enumerate() {
        let o = word(b, i * 4)?;
        let n = word(b, 32 + i * 4)?;
        require(o >= end && o % 64 == 0 && o <= b.len() && n <= (b.len() - o) / width)?;
        end = o + n * width;
        if !trie && i + 1 == fields.len() {
            let count = word(b, 32)?;
            require(n == count.div_ceil(32) * 2)?;
            let mut prefix = 0u32;
            let flags = if town { word(b, 20)? } else { word(b, 0)? };
            if town {
                require(word(b, 52)? == count)?
            }
            for j in 0..n / 2 {
                let p = o + 8 * j;
                if encode {
                    b[p..p + 8].fill(0);
                    continue;
                }
                require(b[p..p + 8] == [0; 8])?;
                let mut mask = 0u32;
                for k in 0..32.min(count - j * 32) {
                    let row = j * 32 + k;
                    if if town {
                        b[flags + row] & 14 != 0
                    } else {
                        b[flags + 2 * row..flags + 2 * row + 2] == [1, 0]
                    } {
                        mask |= 1 << k
                    }
                }
                b[p..p + 4].copy_from_slice(&prefix.to_le_bytes());
                b[p + 4..p + 8].copy_from_slice(&mask.to_le_bytes());
                prefix += mask.count_ones();
            }
            break;
        }
        let f = &mut b[o..end];
        if width == 1 {
            continue;
        }
        let old = f.to_vec();
        for base in (0..width).step_by(4) {
            let w = width.min(4);
            let mut prev = 0u32;
            for j in 0..n {
                let mut val = 0;
                for k in 0..w {
                    let idx = if encode {
                        width * j + base + k
                    } else {
                        n * (base + k) + j
                    };
                    val |= u32::from(old[idx]) << (8 * k)
                }
                if trie || town && (i != 2 || base == 0) {
                    if encode {
                        let x = val;
                        val = val.wrapping_sub(prev);
                        prev = x
                    } else {
                        val = val.wrapping_add(prev);
                        prev = val
                    }
                }
                for k in 0..w {
                    let idx = if encode {
                        n * (base + k) + j
                    } else {
                        width * j + base + k
                    };
                    f[idx] = (val >> (8 * k)) as u8
                }
            }
        }
    }
    Ok(())
}
fn transform(raw: &Raw, e: &SectionEntry, mut b: B, pack: bool) -> Result<B> {
    let id = e.section_id;
    let size = e.raw_len as usize;
    if id == BoundaryGeom as u16 {
        return arcs::convert(raw, &b, size, pack);
    }
    if id == TrieTownFC as u16 {
        return names::convert(raw, &b, size, pack);
    }
    if id == TrieMuni as u16 || id == TownSoA as u16 || id == GridL1 as u16 || id == GridL2 as u16 {
        lanes(&mut b, id, pack)?
    }
    Ok(b)
}
fn crc(h: &[u8]) -> u32 {
    let mut x = crc32fast::Hasher::new();
    x.update(&h[..60]);
    x.update(&h[64..]);
    x.finalize()
}
pub(super) fn run(
    src: File,
    out: &Path,
    level: Option<i32>,
    threads: usize,
    verify: bool,
    json: bool,
) -> Result<()> {
    let start = Instant::now();
    let packing = level.is_some();
    require(src.metadata()?.len() <= MAX as u64)?;
    let mut input = vec![];
    src.take(MAX as u64 + 1).read_to_end(&mut input)?;
    require((64..=MAX).contains(&input.len()))?;
    let mut cur = input.as_slice();
    let mut h = if packing {
        vec![0; 64]
    } else {
        require(&cur[..8] == b"JGPK\x02\0\0\0")?;
        let n = word(cur, 12)?;
        require(n <= 32)?;
        let tab = take(&mut cur, 64 + 20 * n)?;
        require(crc(tab) as usize == word(tab, 60)?)?;
        tab.to_vec()
    };
    let len = if packing { input.len() } else { word(&h, 8)? };
    require((64..=MAX).contains(&len))?;
    // Some 32-bit ABIs only require four-byte alignment for u64.
    let mut storage = vec![0u64; len.div_ceil(8) + 1];
    let bytes = bytemuck::cast_slice_mut::<_, u8>(&mut storage);
    let start_offset = bytes.as_ptr().align_offset(8);
    let raw = bytes
        .get_mut(start_offset..)
        .and_then(|b| b.get_mut(..len))
        .ok_or(BAD)?;
    if packing {
        raw.copy_from_slice(&input)
    } else {
        let plen = word(&h, 48)?;
        require((64..=len).contains(&plen))?;
        raw[..plen].copy_from_slice(take(&mut cur, plen)?)
    }
    let (head, d) = inspect_prefix(raw, len as u64, true)?;
    require(head.format_major == 2 && d.len() <= 32)?;
    let has = |k: SectionKind| d.iter().any(|e| e.section_id == k as u16);
    require(
        ProfileFlags::from_bits_retain(head.profile_flags).matches_sections(has)
            && [
                Metadata, StringPool, TrieMuni, ChomeTable, MuniTable, TownSoA,
            ]
            .into_iter()
            .all(has),
    )?;
    let plen = 64 + 32 * d.len();
    let mut end = plen;
    let mut gaps = raw[..plen].to_vec();
    let mut dir = d.to_vec();
    for e in &dir {
        require(e.codec == 0 && e.raw_len <= FRAME as u64 && e.section_id < 32)?;
        let r = range(e);
        require(end <= r.start && r.end <= len)?;
        gaps.extend(&raw[end..r.start]);
        end = r.end;
    }
    gaps.extend(&raw[end..]);
    if packing {
        jgeocode_core::Dict::open_verified(raw)?;
        h[..8].copy_from_slice(b"JGPK\x02\0\0\0");
        h[8..12].copy_from_slice(&(len as u32).to_le_bytes());
        h[12..16].copy_from_slice(&(dir.len() as u32).to_le_bytes());
        h[16..48].copy_from_slice(&Sha256::digest(&*raw));
        h[48..52].copy_from_slice(&(plen as u32).to_le_bytes());
        h[52..60].copy_from_slice(&head.content_xxh3_64.to_le_bytes());
    } else {
        require(
            word(&h, 12)? == dir.len()
                && word(&h, 48)? == plen
                && h[52..60] == head.content_xxh3_64.to_le_bytes(),
        )?;
        end = plen;
        for e in &dir {
            let r = range(e);
            raw[end..r.start].copy_from_slice(take(&mut cur, r.start - end)?);
            end = r.end
        }
        raw[end..].copy_from_slice(take(&mut cur, len - end)?);
    }
    dir.sort_by_key(|e| e.section_id);
    let mut frames = vec![];
    let mut sections = vec![];
    let mut ready = 0u32;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()?;
    if let Some(l) = level {
        let mut streams = vec![];
        for e in &dir {
            let b = transform(
                &Raw {
                    data: raw,
                    dir: &dir,
                },
                e,
                raw[range(e)].to_vec(),
                true,
            )?;
            require(b.len() <= FRAME)?;
            streams.push(b)
        }
        frames = pool.install(|| {
            streams
                .par_iter()
                .map(|b| zstd::bulk::compress(b, l))
                .collect::<io::Result<Vec<_>>>()
        })?;
        for ((e, b), frame) in dir.iter().zip(streams).zip(&frames) {
            for x in [
                e.section_id as usize,
                dep(e.section_id) as usize,
                b.len(),
                frame.len(),
                crc32fast::hash(&raw[range(e)]) as usize,
            ] {
                write(&mut h, x)
            }
        }
        let checksum = crc(&h);
        h[60..64].copy_from_slice(&checksum.to_le_bytes());
    }
    let mut compressed = Vec::new();
    let mut total = 0;
    for (i, e) in dir.iter().enumerate() {
        let o = 64 + i * 20;
        let m = dep(e.section_id);
        let id = e.section_id;
        require(
            word(&h, o)? == id as usize
                && word(&h, o + 4)? == m as usize
                && ready & m == m
                && ready & (1 << id) == 0,
        )?;
        let n = word(&h, o + 8)?;
        let z = word(&h, o + 12)?;
        require(n <= FRAME && z <= MAX)?;
        require(n <= MAX - total)?;
        total += n;
        if !packing {
            compressed.push((take(&mut cur, z)?, n));
        }
        ready |= 1 << id;
        sections.push(json!({"id":id,"raw_bytes":e.raw_len,"compressed_bytes":z}));
    }
    require(packing || cur.is_empty())?;

    // Inflate independent frames in parallel, then apply inverse transforms
    // in dependency order. No key is reconstructed before its pool CRC.
    let streams = pool.install(|| {
        compressed
            .into_par_iter()
            .map(|(frame, n)| {
                let mut dec = zstd::bulk::Decompressor::new()?;
                dec.window_log_max(27)?;
                let b = dec.decompress(frame, n)?;
                if b.len() != n {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
                Ok(b)
            })
            .collect::<io::Result<Vec<_>>>()
    })?;
    for (i, (e, b)) in dir.iter().zip(streams).enumerate() {
        let o = 64 + i * 20;
        let v = transform(
            &Raw {
                data: raw,
                dir: &dir,
            },
            e,
            b,
            false,
        )?;
        require(
            v.len() == e.raw_len as usize && crc32fast::hash(&v) as usize == word(&h, o + 16)?,
        )?;
        raw[range(e)].copy_from_slice(&v)
    }
    let sha = Sha256::digest(&*raw);
    require(sha[..] == h[16..48])?;
    let size = if packing {
        h.len() + gaps.len() + frames.iter().map(Vec::len).sum::<usize>()
    } else {
        input.len()
    };
    require(size <= MAX)?;
    let (pending, mut dst) = staging(out)?;
    if packing {
        dst.write_all(&h)?;
        dst.write_all(&gaps)?;
        for f in frames {
            dst.write_all(&f)?
        }
    } else {
        dst.write_all(raw)?
    }
    dst.flush()?;
    drop(dst);
    let transfer = start.elapsed().as_secs_f64();
    if verify {
        jgeocode_core::Dict::open_verified(raw)?;
    }
    fs::rename(&pending.0, out)?;
    let elapsed = start.elapsed().as_secs_f64();
    if json {
        println!(
            "{}",
            json!({"format":2,"raw_bytes":len,"packed_bytes":size,"ratio":size as f64/len as f64,"elapsed_s":elapsed,"transfer_s":transfer,"sha256":format!("{sha:x}"),"sections":sections,"threads":threads,"level":level})
        )
    } else {
        println!("JGPK v2 Raw {len} B, package {size} B, {elapsed:.3} s, SHA-256 {sha:x}")
    }
    Ok(())
}

#[test]
fn unaligned_transform_columns() {
    let mut storage = [0u64; 10];
    let b = &mut bytemuck::cast_slice_mut::<_, u8>(&mut storage)[1..70];
    b[..4].copy_from_slice(&64u32.to_le_bytes());
    b[32..36].copy_from_slice(&1u32.to_le_bytes());
    b[64..68].copy_from_slice(&123u32.to_le_bytes());
    assert_eq!(&*column::<u32>(b, 0).unwrap(), &[123]);
    assert!(typed::<u32>(&b[64..]).is_err());
}
