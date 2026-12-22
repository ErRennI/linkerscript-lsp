//! Building green trees.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

use rowan::{GreenNode, GreenToken, NodeOrToken, SyntaxKind};

type GreenElement = NodeOrToken<GreenNode, GreenToken>;

/// Builds a green tree as rowan's `GreenNodeBuilder` does, sharing the
/// same tokens and nodes: each token, and each node of at most three
/// children that are all shared. Rowan's cache keeps no hash of a node:
/// when its table grows, it hashes each node again, child by child down
/// to the tokens, so that parentheses nested thousands deep took time
/// quadratic in their depth. This one keeps the hash of each node.
pub(crate) struct GreenBuilder<'a> {
    /// The nodes being built: their kinds and where their children start
    /// in `children`.
    parents: Vec<(SyntaxKind, usize)>,
    /// The children of the nodes being built, each with its hash, which is
    /// 0 for a node that is not shared.
    children: Vec<(u64, GreenElement)>,
    /// The tokens, by kind and text, with their hashes.
    tokens: HashMap<(SyntaxKind, &'a str), (u64, GreenToken), BuildHasherDefault<FxHasher>>,
    /// The shared nodes, by hash.
    nodes: HashMap<u64, GreenNode, BuildHasherDefault<HashHasher>>,
}

impl<'a> GreenBuilder<'a> {
    pub(crate) fn new() -> Self {
        GreenBuilder {
            parents: Vec::new(),
            children: Vec::new(),
            tokens: HashMap::default(),
            nodes: HashMap::default(),
        }
    }

    pub(crate) fn token(&mut self, kind: SyntaxKind, text: &'a str) {
        let (hash, token) = self
            .tokens
            .entry((kind, text))
            .or_insert_with(|| {
                let mut h = FxHasher::default();
                kind.hash(&mut h);
                text.hash(&mut h);
                (h.finish(), GreenToken::new(kind, text))
            })
            .clone();
        self.children.push((hash, token.into()));
    }

    pub(crate) fn start_node(&mut self, kind: SyntaxKind) {
        self.parents.push((kind, self.children.len()));
    }

    pub(crate) fn finish_node(&mut self) {
        let (kind, first) = self.parents.pop().expect("a node to finish");
        let children = &self.children[first..];
        let hash = if children.len() > 3 {
            0
        } else {
            let mut h = FxHasher::default();
            kind.hash(&mut h);
            let mut shared = true;
            for &(hash, _) in children {
                shared &= hash != 0;
                hash.hash(&mut h);
            }
            if shared {
                h.finish()
            } else {
                0
            }
        };
        // The node shared under `hash`, if any, and whether it is this one.
        let found = (hash != 0)
            .then(|| self.nodes.get(&hash))
            .flatten()
            .map(|node| (same(node, kind, &self.children[first..]), node.clone()));
        let (hash, node) = match found {
            Some((true, node)) => {
                self.children.truncate(first);
                (hash, node)
            }
            found => {
                let node = GreenNode::new(kind, self.children.drain(first..).map(|(_, it)| it));
                match found {
                    // Another node has its hash: this one is not shared.
                    Some(_) => (0, node),
                    None if hash == 0 => (0, node),
                    None => {
                        self.nodes.insert(hash, node.clone());
                        (hash, node)
                    }
                }
            }
        };
        self.children.push((hash, node.into()));
    }

    /// The tree: the one node built at the top.
    pub(crate) fn finish(mut self) -> GreenNode {
        assert_eq!(self.children.len(), 1, "one node at the top");
        match self.children.pop().expect("one node").1 {
            NodeOrToken::Node(node) => node,
            NodeOrToken::Token(_) => panic!("a token at the top"),
        }
    }
}

/// Whether `node` is a node of `kind` with `children`, the very same.
fn same(node: &GreenNode, kind: SyntaxKind, children: &[(u64, GreenElement)]) -> bool {
    node.kind() == kind
        && node.children().len() == children.len()
        && node
            .children()
            .zip(children)
            .all(|(a, (_, b))| match (a, b) {
                (NodeOrToken::Node(a), NodeOrToken::Node(b)) => std::ptr::eq(a, &**b),
                (NodeOrToken::Token(a), NodeOrToken::Token(b)) => std::ptr::eq(a, &**b),
                _ => false,
            })
}

/// The hash function of rustc (and of rowan's cache): fast, for short keys.
#[derive(Default)]
pub(crate) struct FxHasher {
    hash: u64,
}

impl FxHasher {
    fn add(&mut self, word: u64) {
        const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
        self.hash = (self.hash.rotate_left(5) ^ word).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in chunks.by_ref() {
            self.add(u64::from_le_bytes(chunk.try_into().expect("8 bytes")));
        }
        for &byte in chunks.remainder() {
            self.add(u64::from(byte));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }

    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.hash
    }
}

/// A hasher for keys that are hashes already.
#[derive(Default)]
pub(crate) struct HashHasher {
    hash: u64,
}

impl Hasher for HashHasher {
    fn write(&mut self, _: &[u8]) {
        unreachable!("only hashes are hashed")
    }

    fn write_u64(&mut self, i: u64) {
        self.hash = i;
    }

    fn finish(&self) -> u64 {
        self.hash
    }
}
