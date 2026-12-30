//! Recover a key from the first posting when possible. Only aliases that
//! cannot be derived from the display name need a front-coded residual.
use super::*;
use jgeocode_format::{
    ChomeEntry,
    HeaderError::{self, Bounds},
    StrSpan,
    compact::Front,
    comparison_char,
};
struct Names<'a> {
    pool: &'a [u8],
    spans: &'a [StrSpan],
    ch: &'a [ChomeEntry],
}
impl Names<'_> {
    fn get(&self, a: u32, ch: u32) -> std::result::Result<&[u8], HeaderError> {
        let i = if ch > 0 {
            self.ch.get(a as usize).ok_or(Bounds)?.town_idx
        } else {
            a
        };
        let s = self.spans.get(i as usize).ok_or(Bounds)?;
        self.pool
            .get(s.offset as usize..)
            .and_then(|v| v.get(..usize::from(s.len)))
            .ok_or(Bounds)
    }
}
fn norm(name: &[u8]) -> std::result::Result<B, HeaderError> {
    let mut a = String::new();
    for c in std::str::from_utf8(name).map_err(|_| Bounds)?.chars() {
        if let Some(v) = comparison_char(c, a.ends_with(' ')) {
            a.push(v)
        }
    }
    Ok(a.into_bytes())
}
fn residual(b: &mut B, k: &[u8], prev: &[u8]) {
    let p = k.iter().zip(prev).take_while(|(a, b)| a == b).count();
    emit(b, p as u32);
    emit(b, (k.len() - p) as u32);
    b.extend(&k[p..])
}
pub(super) fn convert(raw: &Raw, b: &[u8], size: usize, pack: bool) -> Result<B> {
    let names = Names {
        pool: raw.section(StringPool)?,
        spans: column(raw.section(TownSoA)?, 2)?,
        ch: bytemuck::try_cast_slice(raw.section(ChomeTable)?).map_err(|_| BAD)?,
    };
    let mut last = 0u32;
    if pack {
        let n = word(b, 4)?;
        let fc = Front::read(b, n)?;
        let mut cols = vec![B::new(); 9];
        let mut prev = B::new();
        let mut group = None;
        for i in 0..n {
            emit(&mut cols[0], word(b, 12 + i * 8)? as u32)
        }
        fc.visit(|m, k, count, flags, d| {
            if group != Some(m) {
                prev.clear();
                group = Some(m)
            }
            let mut p = 0;
            var(d, &mut p)?;
            var(d, &mut p)?;
            emit(&mut cols[1], count.into());
            emit(&mut cols[2], flags.into());
            for i in 0..count {
                let a = var(d, &mut p)?;
                let fl = var(d, &mut p)?;
                let c = var(d, &mut p)?;
                emit(&mut cols[3], zz(a.wrapping_sub(last) as i32) as u32);
                last = a;
                emit(&mut cols[4], fl);
                emit(&mut cols[5], c);
                if i == 0 {
                    let name = names.get(a, c)?;
                    let tag = if name.len() > 512 {
                        3
                    } else if name == k {
                        0
                    } else {
                        let v = norm(name)?;
                        if v == k {
                            1
                        } else if v.starts_with(k) {
                            2
                        } else {
                            3
                        }
                    };
                    cols[6].push(tag);
                    match tag {
                        2 => emit(&mut cols[7], k.len() as u32),
                        3 => residual(&mut cols[8], k, &prev),
                        _ => (),
                    }
                }
            }
            prev.clear();
            prev.extend(k);
            Ok(())
        })?;
        return Ok(join(cols));
    }
    let mut r = Columns::new(b, 9)?;
    let n = column::<u32>(raw.section(MuniTable)?, 0)?.len();
    require(n <= 65535 && 8 + n * 8 <= size)?;
    let mut out = b"Y132".to_vec();
    write(&mut out, n);
    out.resize(8 + 8 * n, 0);
    let mut prev = B::new();
    let mut values = B::new();
    for m in 0..n {
        let count = r.v(0)?;
        require(count <= size / 8)?;
        let base = out.len();
        let o = 8 + m * 8;
        out[o..o + 4].copy_from_slice(&(base as u32).to_le_bytes());
        out[o + 4..o + 8].copy_from_slice(&(count as u32).to_le_bytes());
        let end = base + 4 * count.div_ceil(32);
        require(end <= size)?;
        out.resize(end, 0);
        prev.clear();
        for j in 0..count {
            let len = r.v(1)?;
            require((1..=65535).contains(&len))?;
            values.clear();
            emit(&mut values, len as u32);
            emit(&mut values, r.v(2)? as u32);
            let mut key = B::new();
            for i in 0..len {
                last = last.wrapping_add(un(r.v(3)?) as u32);
                let flags = r.v(4)? as u32;
                let ch = r.v(5)? as u32;
                for v in [last, flags, ch] {
                    emit(&mut values, v)
                }
                if i == 0 {
                    let name = names.get(last, ch)?;
                    let mode = r.v(6)?;
                    require(mode == 3 || name.len() <= 512)?;
                    key = match mode {
                        0 => name.to_vec(),
                        1 => norm(name)?,
                        2 => norm(name)?.get(..r.v(7)?).ok_or(BAD)?.to_vec(),
                        3 => {
                            let prefix = r.v(8)?;
                            let suffix = r.v(8)?;
                            require(suffix <= 512 && prefix <= 512 - suffix)?;
                            let mut k = prev.get(..prefix).ok_or(BAD)?.to_vec();
                            k.extend(take(&mut r.0[8], suffix)?);
                            k
                        }
                        _ => return Err(BAD.into()),
                    };
                    require((1..=512).contains(&key.len()) && key > prev)?;
                }
            }
            if j % 32 == 0 {
                let off = (out.len() - base) as u32;
                let p = base + j / 32 * 4;
                out[p..p + 4].copy_from_slice(&off.to_le_bytes());
                prev.clear()
            }
            residual(&mut out, &key, &prev);
            out.extend(&values);
            require(out.len() <= size)?;
            prev = key;
        }
    }
    r.finish()?;
    Front::read(&out, n)?.visit(|_, _, _, _, _| Ok(()))?;
    Ok(out)
}
