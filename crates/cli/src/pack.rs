//! JGPK v1. The original Raw directory and every inter-section gap are
//! verbatim. Each 32-byte descriptor precedes its (length, CRC) table and
//! contiguous independent frames. The table is accessed in bounded batches.
use crate::{
    Pending, Result,
    transform::{self, Layout},
};
use jgeocode_format::{FileHeader, ProfileFlags, SectionEntry, inspect_prefix};
use rayon::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    time::Instant,
};
use xxhash_rust::xxh3::Xxh3;

mod v2;
const CHUNK: usize = 4 << 20;
const MAGIC: &[u8; 6] = b"JGPK\x01\0";

fn require(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err("invalid package structure or checksum".into())
    }
}
fn read<const N: usize>(f: &mut File) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    f.read_exact(&mut b)?;
    Ok(b)
}
fn num<const N: usize>(b: &[u8], pos: usize) -> [u8; N] {
    b[pos..pos + N].try_into().expect("fixed header field")
}
fn seek(f: &mut File, pos: u64) -> io::Result<()> {
    f.seek(SeekFrom::Start(pos)).map(|_| ())
}

struct RawHash {
    sha: Sha256,
    xx: Xxh3,
}
impl RawHash {
    fn add(&mut self, b: &[u8]) {
        self.sha.update(b);
        self.xx.update(b)
    }
    fn copy(&mut self, src: &mut File, dst: &mut File, mut n: u64) -> Result<()> {
        let mut buf = vec![0; n.min(CHUNK as u64) as usize];
        while n > 0 {
            let slice = &mut buf[..n.min(CHUNK as u64) as usize];
            src.read_exact(slice)?;
            self.add(slice);
            dst.write_all(slice)?;
            n -= slice.len() as u64;
        }
        Ok(())
    }
}
fn header(raw: &FileHeader, sha: &[u8]) -> [u8; 64] {
    let mut b = [0; 64];
    b[..6].copy_from_slice(MAGIC);
    b[6..8].copy_from_slice(&raw.section_count.to_le_bytes());
    b[8..16].copy_from_slice(&raw.total_file_size.to_le_bytes());
    b[16..48].copy_from_slice(sha);
    b[48..56].copy_from_slice(&raw.content_xxh3_64.to_le_bytes());
    b[56..60].copy_from_slice(&(CHUNK as u32).to_le_bytes());
    let crc = crc32fast::hash(&b[..60]);
    b[60..].copy_from_slice(&crc.to_le_bytes());
    b
}
fn entry(e: &SectionEntry, n: u64) -> [u8; 32] {
    let mut b = [0; 32];
    b[..2].copy_from_slice(&e.section_id.to_le_bytes());
    b[2] = if e.raw_len <= CHUNK as u64 { 1 } else { 2 };
    b[3] = transform::id(e.section_id);
    b[4..8].copy_from_slice(&(CHUNK as u32).to_le_bytes());
    b[8..16].copy_from_slice(&e.offset.to_le_bytes());
    b[16..24].copy_from_slice(&e.raw_len.to_le_bytes());
    b[24..].copy_from_slice(&n.to_le_bytes());
    b
}
struct Transfer<'a> {
    src: &'a mut File,
    dst: &'a mut File,
    hash: RawHash,
    pool: rayon::ThreadPool,
    level: Option<i32>,
}
impl Transfer<'_> {
    fn section(&mut self, e: &SectionEntry) -> Result<u64> {
        let packing = self.level.is_some();
        let file = if packing {
            &mut *self.dst
        } else {
            &mut *self.src
        };
        let descriptor = file.stream_position()?;
        let count = e.raw_len.div_ceil(CHUNK as u64);
        let table = descriptor.checked_add(32).ok_or("package too large")?;
        let frames = table.checked_add(count * 8).ok_or("package too large")?;
        let declared = if packing {
            seek(file, frames)?;
            0
        } else {
            let b = read::<32>(file)?;
            let size = u64::from_le_bytes(num(&b, 24));
            require(
                b == entry(e, size)
                    && size >= count
                    && frames
                        .checked_add(size)
                        .is_some_and(|n| n <= file.metadata().map_or(0, |m| m.len())),
            )?;
            size
        };
        let mut data_pos = frames;
        let mut layout = Layout::default();
        let batch = self.pool.current_num_threads();
        for first in (0..count).step_by(batch) {
            let last = count.min(first + batch as u64);
            let mut chunks = Vec::with_capacity(batch);
            let table_pos = table + first * 8;
            if let Some(level) = self.level {
                for i in first..last {
                    let pos = i * CHUNK as u64;
                    let mut buf = vec![0; (e.raw_len - pos).min(CHUNK as u64) as usize];
                    self.src.read_exact(&mut buf)?;
                    self.hash.add(&buf);
                    if i == 0 {
                        layout = Layout::new(e.section_id, e.raw_len, &buf)?
                    }
                    chunks.push((pos, buf));
                }
                let result = self.pool.install(|| {
                    chunks
                        .into_par_iter()
                        .map(|(pos, mut b)| {
                            layout.apply(pos, &mut b, false);
                            zstd::bulk::compress(&b, level)
                        })
                        .collect::<io::Result<Vec<_>>>()
                })?;
                seek(self.dst, table_pos)?;
                for b in &result {
                    self.dst.write_all(&u32::try_from(b.len())?.to_le_bytes())?;
                    self.dst.write_all(&crc32fast::hash(b).to_le_bytes())?;
                }
                seek(self.dst, data_pos)?;
                for b in result {
                    self.dst.write_all(&b)?;
                }
                data_pos = self.dst.stream_position()?;
            } else {
                seek(self.src, table_pos)?;
                let meta = (first..last)
                    .map(|_| read::<8>(self.src))
                    .collect::<io::Result<Vec<_>>>()?;
                seek(self.src, data_pos)?;
                for (i, m) in (first..last).zip(meta) {
                    let n = u32::from_le_bytes(num(&m, 0)) as usize;
                    let pos = i * CHUNK as u64;
                    let expected = (e.raw_len - pos).min(CHUNK as u64) as usize;
                    require(
                        n > 0
                            && n <= zstd::zstd_safe::compress_bound(expected)
                            && n as u64 <= declared - (data_pos - frames),
                    )?;
                    let mut b = vec![0; n];
                    self.src.read_exact(&mut b)?;
                    require(
                        crc32fast::hash(&b) == u32::from_le_bytes(num(&m, 4))
                            && zstd::zstd_safe::find_frame_compressed_size(&b) == Ok(n)
                            && zstd::zstd_safe::get_frame_content_size(&b).ok()
                                == Some(Some(expected as u64)),
                    )?;
                    data_pos += n as u64;
                    chunks.push((pos, b));
                }
                let mut result = self.pool.install(|| {
                    chunks
                        .into_par_iter()
                        .map(|(pos, b)| {
                            let expected = (e.raw_len - pos).min(CHUNK as u64) as usize;
                            let mut decoder = zstd::bulk::Decompressor::new()?;
                            decoder.window_log_max(22)?;
                            let mut raw = vec![0; expected];
                            if decoder.decompress_to_buffer(&b, &mut raw[..])? != expected {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "wrong frame size",
                                ));
                            }
                            Ok((pos, raw))
                        })
                        .collect::<io::Result<Vec<_>>>()
                })?;
                if first == 0 {
                    layout = Layout::new(e.section_id, e.raw_len, &result[0].1)?
                }
                self.pool.install(|| {
                    result
                        .par_iter_mut()
                        .for_each(|(pos, b)| layout.apply(*pos, b, true))
                });
                for (_, b) in result {
                    self.hash.add(&b);
                    self.dst.write_all(&b)?;
                }
            }
        }
        let n = data_pos - frames;
        if packing {
            seek(self.dst, descriptor)?;
            self.dst.write_all(&entry(e, n))?;
            seek(self.dst, data_pos)?;
        } else {
            require(n == declared)?
        }
        Ok(n)
    }
}
const MAX_RAW_V1: u64 = 16 << 30;
fn staging(out: &Path) -> Result<(Pending, File)> {
    let mut tmp = out.as_os_str().to_owned();
    tmp.push(format!(".{}.part", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut opts, 0);
    let handle = opts.create_new(true).read(true).write(true).open(&tmp)?;
    Ok((Pending(tmp), handle))
}
pub enum Mode {
    Pack(Option<i32>),
    Unpack,
}
pub fn run(
    path: &Path,
    out: &Path,
    mode: Mode,
    threads: usize,
    verify: bool,
    as_json: bool,
) -> Result<()> {
    let start = Instant::now();
    let packing = matches!(mode, Mode::Pack(_));
    let (input, output) = if packing {
        ("jagc", "jagcp")
    } else {
        ("jagcp", "jagc")
    };
    if path.extension().is_none_or(|x| x != input) || out.extension().is_none_or(|x| x != output) {
        return Err(format!("expected .{input} input and .{output} output").into());
    }
    let mut src = File::open(path)?;
    let src_len = src.metadata()?.len();
    let sig = read::<6>(&mut src)?;
    seek(&mut src, 0)?;
    let v2 = sig[4..] == [2, 0];
    let level = match mode {
        Mode::Pack(l) => Some(l.unwrap_or(if v2 { 19 } else { 9 })),
        Mode::Unpack => None,
    };
    if v2 {
        return v2::run(src, out, level, threads, verify, as_json);
    }
    let mut pkg = [0; 64];
    let raw_len = if packing {
        src_len
    } else {
        src.read_exact(&mut pkg)?;
        require(
            &pkg[..6] == MAGIC && crc32fast::hash(&pkg[..60]) == u32::from_le_bytes(num(&pkg, 60)),
        )?;
        let size = u64::from_le_bytes(num(&pkg, 8));
        if size > MAX_RAW_V1 {
            return Err("JGPK v1 exceeds 16 GiB".into());
        }
        size
    };
    let head = read::<64>(&mut src)?;
    let count = u16::from_le_bytes(num(&head, 12)) as usize;
    let mut aligned = vec![0u64; 8 + 4 * count];
    let prefix = bytemuck::cast_slice_mut(&mut aligned);
    prefix[..64].copy_from_slice(&head);
    src.read_exact(&mut prefix[64..])?;
    let (raw, dir) = inspect_prefix(prefix, raw_len, true)?;
    use jgeocode_format::SectionKind::*;
    require(
        [
            Metadata, StringPool, TrieMuni, TrieTown, ChomeTable, MuniTable, TownSoA,
        ]
        .iter()
        .all(|k| dir.iter().any(|e| e.section_id == *k as u16))
            && dir.iter().all(|e| e.codec == 0)
            && ProfileFlags::from_bits_retain(raw.profile_flags)
                .matches_sections(|k| dir.iter().any(|e| e.section_id == k as u16)),
    )?;
    if !packing {
        require(pkg == header(&raw, &pkg[16..48]))?
    }
    let (pending, mut dst) = staging(out)?;
    if packing {
        dst.write_all(&pkg)?
    }
    dst.write_all(prefix)?;
    let mut tx = Transfer {
        src: &mut src,
        dst: &mut dst,
        level,
        hash: RawHash {
            sha: Sha256::new(),
            xx: Xxh3::new(),
        },
        pool: rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()?,
    };
    tx.hash.sha.update(head);
    tx.hash.add(&prefix[64..]);
    let mut cursor = prefix.len() as u64;
    let mut sections = Vec::new();
    for e in dir {
        tx.hash.copy(tx.src, tx.dst, e.offset - cursor)?;
        let n = tx.section(e)?;
        sections.push(json!({"id":e.section_id,"raw_bytes":e.raw_len,"compressed_bytes":n,"transform":transform::id(e.section_id)}));
        cursor = e.offset + e.raw_len;
    }
    tx.hash.copy(tx.src, tx.dst, raw_len - cursor)?;
    require(tx.src.stream_position()? == src_len && tx.hash.xx.digest() == raw.content_xxh3_64)?;
    let sha = tx.hash.sha.finalize();
    let size = if packing {
        let n = dst.stream_position()?;
        seek(&mut dst, 0)?;
        dst.write_all(&header(&raw, &sha))?;
        n
    } else {
        require(dst.stream_position()? == raw_len && sha[..] == pkg[16..48])?;
        src_len
    };
    dst.flush()?;
    let transfer_s = start.elapsed().as_secs_f64();
    if verify {
        #[cfg(all(windows, target_pointer_width = "64"))]
        crate::bound_verification(&dst, 1 << 30)?;
        // SAFETY: private, newly created file, no further writes until unmap.
        let bytes = unsafe { memmap2::Mmap::map(&dst)? };
        jgeocode_core::Dict::open_verified(&bytes)?;
    }
    drop(dst);
    fs::rename(&pending.0, out)?;
    let elapsed = start.elapsed().as_secs_f64();
    let ratio = size as f64 / raw_len as f64;
    if as_json {
        println!(
            "{}",
            json!({"raw_bytes":raw_len,"packed_bytes":size,"ratio":ratio,"elapsed_s":elapsed,"transfer_s":transfer_s,"sha256":format!("{sha:x}"),"sections":sections,"threads":threads,"level":level})
        );
    } else {
        println!(
            "Raw {raw_len} B, package {size} B ({:.2}%), {elapsed:.3} s, SHA-256 {sha:x}",
            ratio * 100.
        );
    }
    Ok(())
}
