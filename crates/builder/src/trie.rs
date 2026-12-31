use super::*;
#[derive(Default)]
pub struct Keys<T>(pub BTreeMap<String, (u16, Vec<T>)>);
impl<T> Keys<T> {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }
    pub fn add(&mut self, key: String, flags: u16, v: T) {
        let p = self.0.entry(key_of(&key)).or_default();
        p.0 |= flags;
        p.1.push(v)
    }
}
#[derive(Default)]
struct Branch {
    children: BTreeMap<u8, Branch>,
    leaf: Option<i32>,
}
pub struct Forest<T> {
    nodes: Vec<DaNode>,
    slices: Vec<PostingSlice>,
    values: Vec<T>,
    cursor: usize,
}
const FREE: DaNode = DaNode {
    base: 0,
    check: u32::MAX,
};
impl<T: Pod> Forest<T> {
    pub fn new() -> Self {
        Self {
            nodes: vec![FREE],
            slices: vec![],
            values: vec![],
            cursor: 1,
        }
    }
    pub fn insert(&mut self, keys: Keys<T>) -> Result<u32> {
        if keys.0.is_empty() {
            return Ok(0);
        }
        let mut tree = Branch::default();
        for (key, (flags, items)) in keys.0 {
            if key.is_empty() || key.contains('\0') || key.len() > 512 {
                return Err("invalid trie key".into());
            }
            let mut n = &mut tree;
            for b in key.bytes().chain([0]) {
                n = n.children.entry(b).or_default()
            }
            n.leaf = Some(!i32::try_from(self.slices.len())?);
            self.slices.push(PostingSlice {
                offset: self.values.len().try_into()?,
                count: items.len().try_into()?,
                flags,
            });
            self.values.extend(items);
        }
        let root = self.nodes.len().try_into()?;
        self.nodes.push(DaNode {
            base: 0,
            check: ROOT_MARKER,
        });
        self.place(tree, root)?;
        Ok(root)
    }
    fn place(&mut self, tree: Branch, id: u32) -> Result<()> {
        if let Some(value) = tree.leaf {
            self.nodes[id as usize].base = value;
            return Ok(());
        }
        let mut base = self.cursor;
        while tree.children.keys().any(|&b| {
            self.nodes
                .get(base + b as usize)
                .is_some_and(|n| n.check != u32::MAX)
        }) {
            base += 1
        }
        self.nodes[id as usize].base = base.try_into()?;
        for &b in tree.children.keys() {
            let i = base + b as usize;
            if self.nodes.len() <= i {
                self.nodes.resize(i + 1, FREE)
            }
            self.nodes[i].check = id;
        }
        while self
            .nodes
            .get(self.cursor)
            .is_some_and(|n| n.check != u32::MAX)
        {
            self.cursor += 1
        }
        for (b, child) in tree.children {
            self.place(child, (base + b as usize).try_into()?)?
        }
        Ok(())
    }
    pub fn finish(self) -> Result<Vec<u8>> {
        compound(&[col(&self.nodes), col(&self.slices), col(&self.values)])
    }
}

pub fn key_of(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if let Some(k) = comparison_char(c, out.ends_with(' ')) {
            out.push(k)
        }
    }
    out
}

#[derive(Default)]
pub struct Front {
    groups: Vec<(u32, u32)>,
    data: Vec<u8>,
}
impl Front {
    pub fn insert(&mut self, keys: Keys<TownPosting>) -> Result<u32> {
        let n = keys.0.len();
        let o = self.data.len();
        self.groups.push((o.try_into()?, n.try_into()?));
        self.data.resize(o + 4 * n.div_ceil(32), 0);
        let mut prev = String::new();
        for (i, (key, (flags, items))) in keys.0.into_iter().enumerate() {
            if key.is_empty()
                || key.len() > 512
                || key.contains('\0')
                || items.is_empty()
                || items.len() > 65535
            {
                return Err("invalid compact posting".into());
            }
            if i % 32 == 0 {
                prev.clear();
                let p = o + i / 32 * 4;
                let rel = u32::try_from(self.data.len() - o)?;
                self.data[p..p + 4].copy_from_slice(&rel.to_le_bytes());
            }
            let common = prev
                .bytes()
                .zip(key.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let b = &mut self.data;
            put_var(b, common);
            put_var(b, key.len() - common);
            b.extend(&key.as_bytes()[common..]);
            put_var(b, items.len());
            put_var(b, flags as usize);
            for p in items {
                put_var(b, p.target_id as usize);
                put_var(b, p.entry_flags as usize);
                put_var(b, p.chome_count as usize)
            }
            prev = key;
        }
        Ok(if n == 0 {
            0
        } else {
            self.groups.len().try_into()?
        })
    }
    pub fn finish(self) -> Result<Vec<u8>> {
        let base = u32::try_from(8 + self.groups.len() * 8)?;
        let mut v = b"Y132".to_vec();
        v.extend((self.groups.len() as u32).to_le_bytes());
        for (p, n) in self.groups {
            v.extend(p.checked_add(base).ok_or("FC offset")?.to_le_bytes());
            v.extend(n.to_le_bytes())
        }
        v.extend(self.data);
        u32::try_from(v.len())?;
        Ok(v)
    }
}
fn put_var(b: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        b.push(n as u8 | 128);
        n >>= 7
    }
    b.push(n as u8)
}

#[test]
fn y132_cross_bucket_multibyte_shared_lead_byte() {
    let keys = || {
        let mut keys = Keys::new();
        let mut add = |s: String, id| {
            keys.add(
                s,
                0,
                TownPosting {
                    target_id: id,
                    entry_flags: 0,
                    chome_count: 0,
                },
            )
        };
        add("一".into(), 0);
        for i in 1..31 {
            add(format!("一{i:02}"), i);
        }
        add("北".into(), 31);
        add("北町".into(), 32);
        for i in 33..64 {
            add(format!("北町{i:02}"), i);
        }
        add("南".into(), 64);
        keys
    };
    let mut forest = Forest::new();
    let root = forest.insert(keys()).unwrap();
    let bytes = forest.finish().unwrap();
    let da = Trie::<TownPosting>::read(&bytes).unwrap();
    let mut front = Front::default();
    front.insert(keys()).unwrap();
    let data = front.finish().unwrap();
    let fc = jgeocode_format::compact::Front::read(&data, 1).unwrap();
    let item = |n, p: &TownPosting| (n, p.target_id, p.entry_flags, p.chome_count);
    for (q, expected) in [
        ("南1", vec![(3, 64, 0, 0)]),
        ("北町1", vec![(3, 31, 0, 0), (6, 32, 0, 0)]),
    ] {
        let mut a = vec![];
        let mut b = vec![];
        da.prefixes(root, q, |n, _, ps| a.extend(ps.iter().map(|p| item(n, p))));
        fc.prefixes(0, q, |n, p| b.push(item(n, p))).unwrap();
        assert_eq!(a, expected);
        assert_eq!(a, b);
    }
}
