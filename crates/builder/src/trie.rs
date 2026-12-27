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
