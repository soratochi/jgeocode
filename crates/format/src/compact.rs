//! Raw v2. Y132, municipality count, then (absolute start, key count)
//! pairs in LE. Each municipality starts with relative u32 bucket offsets.
//! A bucket has at most 32 (byte LCP, suffix length, suffix, count, flags,
//! postings) records. Integers within records are canonical unsigned LEB128.
use super::{
    HeaderError::{self, Bounds, InvalidIndex},
    TownPosting,
};
type R<T> = Result<T, HeaderError>;
pub const BUCKET: usize = 32;
pub fn word(b: &[u8], i: usize) -> R<usize> {
    let bytes = b.get(i..).and_then(|x| x.get(..4)).ok_or(Bounds)?;
    Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| Bounds)?) as usize)
}
pub fn var(b: &[u8], p: &mut usize) -> R<u32> {
    let mut x = 0;
    for n in 0..5 {
        let a = *b.get(*p).ok_or(Bounds)?;
        *p += 1;
        if n == 4 && a > 15 || n > 0 && a == 0 {
            return Err(InvalidIndex);
        }
        x |= u32::from(a & 127) << (n * 7);
        if a < 128 {
            return Ok(x);
        }
    }
    Err(InvalidIndex)
}
pub fn emit(b: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        b.push(n as u8 | 128);
        n >>= 7
    }
    b.push(n as u8)
}
pub fn posting(b: &[u8], p: &mut usize) -> R<TownPosting> {
    Ok(TownPosting {
        target_id: var(b, p)?,
        entry_flags: var(b, p)?.try_into().map_err(|_| Bounds)?,
        chome_count: var(b, p)?.try_into().map_err(|_| Bounds)?,
    })
}
#[derive(Clone, Copy)]
pub struct Front<'a> {
    b: &'a [u8],
    n: usize,
}
fn key<'a>(b: &[u8], p: &mut usize, buf: &'a mut [u8; 512], last: usize) -> R<&'a [u8]> {
    let n = var(b, p)? as usize;
    let suffix = var(b, p)? as usize;
    let end = n.checked_add(suffix).ok_or(Bounds)?;
    if n > last || suffix == 0 {
        return Err(InvalidIndex);
    }
    buf.get_mut(n..end)
        .ok_or(Bounds)?
        .copy_from_slice(b.get(*p..).and_then(|a| a.get(..suffix)).ok_or(Bounds)?);
    *p += suffix;
    buf.get(..end).ok_or(Bounds)
}
impl<'a> Front<'a> {
    pub fn read(b: &'a [u8], n: usize) -> R<Self> {
        if b.get(..4) != Some(b"Y132")
            || word(b, 4)? != n
            || n > 65535
            || b.len() > u32::MAX as usize
        {
            return Err(InvalidIndex);
        }
        let this = Self { b, n };
        if n == 0 || word(b, 8)? != 8 + 8 * n {
            return Err(InvalidIndex);
        }
        for m in 0..n {
            let (g, num) = this.group(m)?;
            let nb = num.div_ceil(BUCKET);
            if nb > g.len() / 4 || num == 0 && !g.is_empty() {
                return Err(Bounds);
            }
            let mut prev = 0;
            for j in 0..nb {
                let o = word(g, j * 4)?;
                if j == 0 && o != nb * 4 || o <= prev || o >= g.len() {
                    return Err(InvalidIndex);
                }
                prev = o
            }
        }
        Ok(this)
    }
    fn group(self, m: usize) -> R<(&'a [u8], usize)> {
        if m >= self.n {
            return Err(Bounds);
        }
        let o = 8 + 8 * m;
        let end = if m + 1 == self.n {
            self.b.len()
        } else {
            word(self.b, o + 8)?
        };
        Ok((
            self.b.get(word(self.b, o)?..end).ok_or(Bounds)?,
            word(self.b, o + 4)?,
        ))
    }
    pub fn visit(self, mut f: impl FnMut(usize, &[u8], u16, u16, &[u8]) -> R<()>) -> R<()> {
        let mut buf = [0; 512];
        let mut prev = [0; 512];
        for m in 0..self.n {
            let (g, n) = self.group(m)?;
            let mut p = n.div_ceil(BUCKET) * 4;
            let mut last = 0;
            for j in 0..n {
                let head = j % BUCKET == 0;
                if head && word(g, j / BUCKET * 4)? != p {
                    return Err(InvalidIndex);
                }
                let mut start = p;
                let lcp = var(g, &mut start)? as usize;
                let k = key(g, &mut p, &mut buf, if head { 0 } else { last })?;
                let old = prev.get(..last).ok_or(Bounds)?;
                if k <= old
                    || k.contains(&0)
                    || std::str::from_utf8(k).is_err()
                    || (!head && old.get(lcp) == k.get(lcp))
                {
                    return Err(InvalidIndex);
                }
                last = k.len();
                prev.get_mut(..last).ok_or(Bounds)?.copy_from_slice(k);
                let a = p;
                let count = u16::try_from(var(g, &mut p)?).map_err(|_| Bounds)?;
                if count == 0 {
                    return Err(InvalidIndex);
                }
                let flags = var(g, &mut p)?.try_into().map_err(|_| Bounds)?;
                for _ in 0..count {
                    posting(g, &mut p)?;
                }
                f(m, k, count, flags, g.get(a..p).ok_or(Bounds)?)?
            }
            if p != g.len() {
                return Err(InvalidIndex);
            }
        }
        Ok(())
    }
    pub fn validate(
        self,
        roots: &[u32],
        mut check: impl FnMut(usize, &TownPosting) -> R<()>,
    ) -> R<()> {
        if roots.len() != self.n {
            return Err(Bounds);
        }
        for (i, &r) in roots.iter().enumerate() {
            if r as usize != if self.group(i)?.1 == 0 { 0 } else { i + 1 } {
                return Err(InvalidIndex);
            }
        }
        self.visit(|m, _, n, flags, b| {
            if flags != 0 {
                return Err(InvalidIndex);
            }
            let mut p = 0;
            var(b, &mut p)?;
            var(b, &mut p)?;
            for _ in 0..n {
                let item = posting(b, &mut p)?;
                if (item.entry_flags & super::CHOME_STEM != 0) != (item.chome_count != 0)
                    || item.entry_flags
                        & !(super::CHOME_STEM
                            | super::IS_ALIAS
                            | super::OAZA_OMITTED
                            | super::AMBIGUOUS
                            | super::CHOME_ARABIC)
                        != 0
                {
                    return Err(InvalidIndex);
                }
                check(m, &item)?
            }
            Ok(())
        })
    }
    // Search the predecessor bucket. A shorter matching key can live in an
    // earlier bucket, but never exceed its LCP with the current predecessor.
    pub fn prefixes(self, m: usize, s: &str, mut visit: impl FnMut(usize, &TownPosting)) -> R<()> {
        let (g, n) = self.group(m)?;
        let mut q = s.as_bytes().get(..s.len().min(512)).ok_or(Bounds)?;
        let mut buf = [0; 512];
        let mut hits = [(0u16, 0u32); 512];
        let mut count = 0;
        while !q.is_empty() {
            let (mut lo, mut hi) = (0, n.div_ceil(BUCKET));
            while lo < hi {
                let j = (lo + hi) / 2;
                let mut p = word(g, 4 * j)?;
                if key(g, &mut p, &mut buf, 0)? <= q {
                    lo = j + 1
                } else {
                    hi = j
                }
            }
            if lo == 0 {
                break;
            }
            let mut p = word(g, 4 * (lo - 1))?;
            let mut last = 0;
            let mut common = 0;
            // A matching key before this bucket must be a strict prefix
            // of its first key, or end before the first differing byte.
            let begin = count;
            for i in 0..BUCKET.min(n - (lo - 1) * BUCKET) {
                let k = key(g, &mut p, &mut buf, last)?;
                last = k.len();
                if k > q {
                    break;
                }
                if i == 0 && lo > 1 {
                    common = k
                        .iter()
                        .zip(q)
                        .take_while(|(a, b)| a == b)
                        .count()
                        .min(last - 1)
                }
                if q.starts_with(k) {
                    *hits.get_mut(count).ok_or(Bounds)? = (last as u16, p as u32);
                    count += 1;
                    if q.len() == last {
                        break;
                    }
                }
                let len = var(g, &mut p)?;
                var(g, &mut p)?;
                for _ in 0..len {
                    posting(g, &mut p)?;
                }
            }
            hits.get_mut(begin..count).ok_or(Bounds)?.reverse();
            q = q.get(..common).ok_or(Bounds)?;
        }
        for &(l, pos) in hits.get(..count).ok_or(Bounds)?.iter().rev() {
            let mut p = pos as usize;
            let n = var(g, &mut p)?;
            var(g, &mut p)?;
            for _ in 0..n {
                visit(l as usize, &posting(g, &mut p)?)
            }
        }
        Ok(())
    }
}
/// Every group of 32 input rows stores a prefix count and a presence mask.
pub fn rank(words: &[u32], i: usize) -> Option<usize> {
    let p = i / 32 * 2;
    let bits = *words.get(p + 1)?;
    let bit = 1u32 << (i % 32);
    (bits & bit != 0).then_some(())?;
    (*words.get(p)? as usize).checked_add((bits & (bit - 1)).count_ones() as usize)
}
pub fn check_rank(words: &[u32], len: usize, mut present: impl FnMut(usize) -> bool) -> R<usize> {
    if words.len() != len.div_ceil(32) * 2 {
        return Err(Bounds);
    }
    let mut n = 0usize;
    for (j, row) in words.chunks_exact(2).enumerate() {
        let mut mask = 0u32;
        for i in 0..32.min(len - j * 32) {
            if present(j * 32 + i) {
                mask |= 1 << i
            }
        }
        if row.first().copied() != Some(n as u32) || row.get(1) != Some(&mask) {
            return Err(InvalidIndex);
        }
        n += mask.count_ones() as usize;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn buckets_prefixes_and_corruption() {
        let mut b = b"Y132".to_vec();
        for x in [1u32, 16, 65, 12, 12 + 32 * 8, 12 + 64 * 8] {
            b.extend(x.to_le_bytes())
        }
        for i in 0..65u8 {
            b.extend([0, 1, 32 + i, 1, 0, i, 0, 0]);
        }
        let check = |v: &[u8]| {
            Front::read(v, 1)?.validate(&[1], |_, p| {
                if p.target_id < 65 {
                    Ok(())
                } else {
                    Err(Bounds)
                }
            })
        };
        check(&b).unwrap();
        let mut got = vec![];
        Front::read(&b, 1)
            .unwrap()
            .prefixes(0, "A123", |n, p| got.push((n, p.target_id)))
            .unwrap();
        assert_eq!(got, [(1, 33)]);
        for (i, x) in [
            (0, 0),
            (8, 0),
            (12, 0),
            (16, 0),
            (20, 11),
            (24, 255),
            (28, 1),
            (29, 0),
            (30, 255),
            (31, 0),
            (33, 66),
            (36, 5),
            (38, 32),
        ] {
            let mut bad = b.clone();
            assert_ne!(bad[i], x);
            bad[i] = x;
            assert!(check(&bad).is_err(), "{i}");
        }
        for n in 0..b.len() {
            assert!(check(&b[..n]).is_err())
        }
    }
    #[test]
    fn cross_bucket_prefix_order() {
        let mut b = b"Y132".to_vec();
        for x in [1u32, 16, 33, 8, 8 + 32 * 8] {
            b.extend(x.to_le_bytes())
        }
        b.extend([0, 1, b'A', 1, 0, 1, 0, 0]);
        for i in 1..32u8 {
            b.extend([1, 1, 32 + i, 1, 0, i, 0, 0]);
        }
        b.extend([0, 2, b'A', b'B', 2, 0, 42, 0, 0, 43, 0, 0]);
        let f = Front::read(&b, 1).unwrap();
        f.validate(&[1], |_, _| Ok(())).unwrap();
        let mut got = vec![];
        f.prefixes(0, "ABC", |n, p| got.push((n, p.target_id)))
            .unwrap();
        assert_eq!(got, [(1, 1), (2, 42), (2, 43)])
    }
}
