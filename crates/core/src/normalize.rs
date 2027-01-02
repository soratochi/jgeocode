use super::WarningFlags as W;
use arrayvec::ArrayString;
pub const MAX_ADDR_SCAN_BYTES: usize = 512;
pub struct Scan<'a> {
    pub raw: &'a str,
    pub text: ArrayString<MAX_ADDR_SCAN_BYTES>,
    map: [u16; MAX_ADDR_SCAN_BYTES + 1],
    pub warnings: W,
}
impl<'a> Scan<'a> {
    pub fn new(raw: &'a str) -> Self {
        let mut s = Self {
            raw,
            text: ArrayString::new(),
            map: [0; 513],
            warnings: W::empty(),
        };
        for (i, c) in raw.char_indices() {
            let end = i + c.len_utf8();
            if end > MAX_ADDR_SCAN_BYTES {
                s.warnings |= W::SCAN_TRUNCATED;
                break;
            }
            if let Some(ch) = jgeocode_format::comparison_char(c, s.text.ends_with(' ')) {
                let _ = s.text.try_push(ch);
            } else if !matches!(c, ' ' | '　' | '\t') {
                s.warnings |= W::INVISIBLE_CHAR_STRIPPED
            }
            if let Some(v) = s.map.get_mut(s.text.len()) {
                *v = end as u16
            }
        }
        s
    }
    pub fn pos(&self, i: usize) -> usize {
        self.map.get(i).copied().unwrap_or(0) as usize
    }
    pub fn rest(&self, i: usize) -> &str {
        self.text.get(i..).unwrap_or("")
    }
    pub fn complete(&self, i: usize) -> bool {
        i < self.text.len() || self.pos(i) == self.raw.len()
    }
}
pub fn digit(c: char) -> bool {
    c.is_ascii_digit() || "〇零一二三四五六七八九十百千".contains(c)
}
pub fn starts(s: &str) -> bool {
    s.starts_with(digit)
}
pub fn separator(c: char) -> bool {
    "-－‐ーのノ–—−―‑ｰ﹣‒ ".contains(c)
}
pub fn number(s: &str) -> Option<(u32, usize)> {
    let end = s.find(|c| !digit(c)).unwrap_or(s.len());
    let token = s.get(..end)?;
    if token.is_empty() {
        return None;
    }
    if token.starts_with(|c: char| c.is_ascii_digit()) {
        return token
            .bytes()
            .try_fold(0u32, |n, b| {
                if b.is_ascii_digit() {
                    n.checked_mul(10)?.checked_add((b - b'0') as u32)
                } else {
                    None
                }
            })
            .map(|n| (n, end));
    }
    let units = token.contains(['十', '百', '千']);
    let mut val = 0u32;
    let mut prev = 10000;
    let mut pending = None;
    for c in token.chars() {
        let unit: u32 = match c {
            '十' => 10,
            '百' => 100,
            '千' => 1000,
            _ => 0,
        };
        if unit > 0 {
            if unit >= prev {
                return None;
            }
            val = val.checked_add(unit.checked_mul(pending.take().unwrap_or(1))?)?;
            prev = unit;
        } else {
            let d = if c == '零' {
                0
            } else {
                "〇一二三四五六七八九".chars().position(|x| x == c)? as u32
            };
            if units {
                if d == 0 || pending.replace(d).is_some() {
                    return None;
                }
            } else {
                val = val.checked_mul(10)?.checked_add(d)?
            }
        }
    }
    Some((val.checked_add(pending.unwrap_or(0))?, end))
}
// Skip only one connector. Never strip a prolonged sound mark from a building name.
pub fn skip(s: &str, first: bool) -> usize {
    let Some(c) = s.chars().next() else { return 0 };
    let n = c.len_utf8();
    if (separator(c) || (!first && c == '之')) && (c == ' ' || s.get(n..).is_some_and(starts)) {
        return n;
    }
    if !first {
        for word in ["番地の", "番地", "番", "号"] {
            if s.starts_with(word) {
                return word.len();
            }
        }
    }
    0
}
pub fn valid(s: &str) -> bool {
    s.is_empty() || s.starts_with(separator) || starts(s)
}
pub fn street(s: &str) -> bool {
    let base = s
        .strip_suffix("丁目")
        .or_else(|| s.strip_suffix("筋目"))
        .and_then(|a| {
            let b = a
                .trim_end_matches(|c: char| c.is_ascii_digit() || "一二三四五六七八九".contains(c));
            (b.len() < a.len()).then_some(b)
        })
        .unwrap_or(s);
    [
        "上る",
        "上ル",
        "あがる",
        "下る",
        "下ル",
        "さがる",
        "東入",
        "東入る",
        "東入ル",
        "西入",
        "西入る",
        "西入ル",
    ]
    .iter()
    .any(|x| {
        base.strip_suffix(x).is_some_and(|name| {
            name.chars()
                .any(|c| c.is_alphabetic() && !digit(c) && !"万億兆".contains(c))
        })
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numerals() {
        for (s, n) in [
            ("百二十三", 123),
            ("一〇五", 105),
            ("千十一", 1011),
            ("4294967295", u32::MAX),
        ] {
            assert_eq!(number(s), Some((n, s.len())))
        }
        for s in ["十〇", "十百", "二三十", "4294967296", "八2"] {
            assert_eq!(number(s), None)
        }
    }
}
