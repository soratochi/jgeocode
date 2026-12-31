use super::*;
use std::{
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
};
use xxhash_rust::xxh3::Xxh3;

// One append-only file per column. Counts and CSR offsets stay global.
pub struct Column {
    file: File,
    pub count: usize,
    bytes: u64,
}
impl Column {
    pub fn new(dir: &Path, name: &str) -> Result<Self> {
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join(name))?;
        Ok(Self {
            file,
            count: 0,
            bytes: 0,
        })
    }
    pub fn append<T: Pod>(&mut self, items: &[T]) -> Result<()> {
        let data = bytemuck::cast_slice(items);
        self.file.write_all(data)?;
        self.bytes += data.len() as u64;
        self.count = self
            .count
            .checked_add(items.len())
            .ok_or("column overflow")?;
        Ok(())
    }
}
pub struct Section {
    id: SectionKind,
    size: u64,
    header: Option<SubHeader>,
    columns: Vec<Column>,
}
impl Section {
    pub fn raw(id: SectionKind, c: Column) -> Self {
        Self {
            id,
            size: c.bytes,
            header: None,
            columns: vec![c],
        }
    }
    pub fn save(dir: &Path, id: SectionKind, data: &[u8]) -> Result<Self> {
        let mut c = Column::new(dir, &format!("{id:?}"))?;
        c.append(data)?;
        Ok(Self::raw(id, c))
    }
    pub fn grouped(id: SectionKind, columns: Vec<Column>) -> Result<Self> {
        let mut h = SubHeader::zeroed();
        let mut size = 64u64;
        for (i, c) in columns.iter().enumerate() {
            size = size.next_multiple_of(64);
            h.offsets[i] = size.try_into()?;
            h.counts[i] = c.count.try_into()?;
            size += c.bytes;
        }
        Ok(Self {
            id,
            size,
            header: Some(h),
            columns,
        })
    }
}

pub fn emit(
    out: impl Write + Seek,
    mut h: FileHeader,
    sections: Vec<Section>,
    audit: &mut Value,
) -> Result<()> {
    let mut w = BufWriter::with_capacity(1024 * 1024, out);
    let mut offset = 64 + 32 * sections.len() as u64;
    let mut directory = Vec::new();
    for s in &sections {
        offset = offset.next_multiple_of(64);
        let e = SectionEntry {
            section_id: s.id as u16,
            align_pow2: 6,
            offset,
            stored_len: s.size,
            raw_len: s.size,
            ..SectionEntry::zeroed()
        };
        directory.extend_from_slice(bytemuck::bytes_of(&e));
        audit["section_bytes"][format!("{:?}", s.id)] = json!(s.size);
        offset = offset.checked_add(s.size).ok_or("file size overflow")?;
    }
    // Directory bytes are known from the spools and belong to the hashed prefix.
    w.write_all(&[0; 64])?;
    let mut hash = Xxh3::new();
    let mut write = |data: &[u8]| -> std::io::Result<()> {
        w.write_all(data)?;
        hash.update(data);
        Ok(())
    };
    write(&directory)?;
    let mut pos = 64 + directory.len() as u64;
    let mut buf = vec![0; 1024 * 1024];
    for section in sections {
        let pad = pos.next_multiple_of(64) - pos;
        write(&[0; 64][..pad as usize])?;
        pos += pad;
        if let Some(sh) = section.header {
            write(bytemuck::bytes_of(&sh))?;
            pos += 64;
        }
        for mut c in section.columns {
            let pad = pos.next_multiple_of(64) - pos;
            write(&[0; 64][..pad as usize])?;
            pos += pad;
            c.file.rewind()?;
            let mut left = c.bytes;
            while left != 0 {
                let n = left.min(buf.len() as u64) as usize;
                c.file.read_exact(&mut buf[..n])?;
                write(&buf[..n])?;
                left -= n as u64;
                pos += n as u64;
            }
        }
    }
    if pos != offset {
        return Err("section size mismatch".into());
    }
    h.magic = MAGIC;
    h.format_major = raw_version(h.profile_flags);
    h.total_file_size = pos;
    h.content_xxh3_64 = hash.digest();
    h.header_crc32 = crc32fast::hash(&bytemuck::bytes_of(&h)[..60]);
    w.seek(SeekFrom::Start(0))?;
    w.write_all(bytemuck::bytes_of(&h))?;
    w.flush()?;
    audit["total_bytes"] = json!(pos);
    Ok(())
}
