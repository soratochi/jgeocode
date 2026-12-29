//! Package v1 operates on whole records within a frame. Partial records,
//! subheaders, and padding pass through unchanged. No trie reconstruction.
use jgeocode_format::{SectionKind::*, SubHeader};
use std::io::{self, ErrorKind};

pub fn id(section: u16) -> u8 {
    if section == BlockSoA as u16 {
        1
    } else if section == RevPoints as u16 {
        2
    } else if section == TrieTown as u16 || section == TrieMuni as u16 {
        3
    } else {
        0
    }
}
#[derive(Clone, Copy)]
struct Column {
    start: u64,
    end: u64,
    width: usize,
    delta: usize,
}
#[derive(Default)]
pub struct Layout(Vec<Column>);
impl Layout {
    pub fn new(section: u16, len: u64, first: &[u8]) -> io::Result<Self> {
        let specs: &[(usize, usize)] = match id(section) {
            1 => &[(8, 8), (2, 0), (2, 0), (1, 0), (4, 4)],
            2 => &[(16, 0), (24, 0), (16, 0)],
            3 => &[
                (8, 4),
                (8, 4),
                if section == TrieMuni as u16 {
                    (2, 0)
                } else {
                    (8, 4)
                },
            ],
            _ => return Ok(Self::default()),
        };
        let invalid = || io::Error::new(ErrorKind::InvalidData, "invalid transform columns");
        let header: SubHeader = bytemuck::pod_read_unaligned(first.get(..64).ok_or_else(invalid)?);
        let mut cols = Vec::<Column>::new();
        for (i, &(width, delta)) in specs.iter().enumerate() {
            let start = u64::from(header.offsets[i]);
            let end = start + u64::from(header.counts[i]) * width as u64;
            if start < 64
                || start % 64 != 0
                || end > len
                || cols
                    .iter()
                    .any(|c| start < end && start < c.end && c.start < end)
            {
                return Err(invalid());
            }
            if end > start {
                cols.push(Column {
                    start,
                    end,
                    width,
                    delta,
                });
            }
        }
        Ok(Self(cols))
    }
    pub fn apply(&self, offset: u64, data: &mut [u8], inverse: bool) {
        let mut scratch = Vec::new();
        for &Column {
            start,
            end,
            width,
            delta,
        } in &self.0
        {
            let w = width as u64;
            let lo = start + offset.saturating_sub(start).div_ceil(w) * w;
            let hi = end.min(offset + data.len() as u64);
            if lo >= hi || width == 1 {
                continue;
            }
            let count = ((hi - lo) / w) as usize;
            let pos = (lo - offset) as usize;
            let bytes = &mut data[pos..pos + count * width];
            scratch.resize(bytes.len(), 0);
            if !inverse && delta != 0 {
                difference(bytes, width, delta, false)
            }
            for i in 0..width {
                let lane = &mut scratch[i * count..(i + 1) * count];
                if inverse {
                    for (r, &x) in bytes[i * count..(i + 1) * count].iter().enumerate() {
                        scratch[r * width + i] = x
                    }
                } else {
                    for (out, record) in lane.iter_mut().zip(bytes.chunks_exact(width)) {
                        *out = record[i]
                    }
                }
            }
            bytes.copy_from_slice(&scratch);
            if inverse && delta != 0 {
                difference(bytes, width, delta, true)
            }
        }
    }
}
// Modular differences on independent little-endian lanes, reset per frame.
fn difference(bytes: &mut [u8], width: usize, delta: usize, inverse: bool) {
    let mut prev = [0u64; 2];
    for record in bytes.chunks_exact_mut(width) {
        for (last, field) in prev.iter_mut().zip(record.chunks_exact_mut(delta)) {
            let mut word = [0; 8];
            word[..delta].copy_from_slice(field);
            let a = u64::from_le_bytes(word);
            let x = if inverse {
                a.wrapping_add(*last)
            } else {
                a.wrapping_sub(*last)
            };
            *last = if inverse { x } else { a };
            field.copy_from_slice(&x.to_le_bytes()[..delta]);
        }
    }
}
