//! Unity YAML value tree.
//!
//! The parser produces a tree of [`UnityNode`]s in document order. A node
//! is a `(name, value, children)` triple — the exact shape emitted to JSON,
//! and readable directly from Rust via [`UnityNode::get`] /
//! [`UnityNode::children_iter`].
//!
//! Scalar values keep Unity's source representation pending a look at the
//! type tag (see [`UnityTag`]). Numbers parse to [`f64`]/[`i64`]/[`u64`]
//! eagerly; anything unparseable stays a [`UnityValue::Str`] with the raw
//! text preserved so no information is lost.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Tag carried by a Unity YAML node: the per-document `!u!<class>` tag id,
/// or `Untagged` for plain YAML values. Tracking it on the node means the
/// JSON does not need an extra `anchorToClass` side table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum UnityTag {
    /// Plain YAML scalar/map/sequence with no `!u!` class tag.
    Untagged,
    /// Carries the `!u!<n>` class id found on the document header.
    Class(u32),
}

impl<'de> Deserialize<'de> for UnityTag {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // Only the compact `{"class": n}` variant is round-tripped; anything
        // else falls back to Untagged.
        let v = serde_json::Value::deserialize(deserializer)?;
        let n = v
            .get("class")
            .or_else(|| v.get("Class"))
            .and_then(|c| c.as_u64())
            .and_then(|n| u32::try_from(n).ok());
        Ok(match n {
            Some(n) => UnityTag::Class(n),
            None => UnityTag::Untagged,
        })
    }
}

impl Default for UnityTag {
    fn default() -> Self {
        UnityTag::Untagged
    }
}

impl UnityTag {
    pub fn class_id(self) -> Option<i64> {
        match self {
            UnityTag::Class(n) => Some(n as i64),
            UnityTag::Untagged => None,
        }
    }
}

/// Scalar values of a Unity YAML document.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum UnityValue {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Str(String),
    /// Raw bytes from a scalar that wasn't valid UTF-8 text (rare in
    /// practice: text mode data-blobs are still ASCII hex). Rendered to
    /// JSON as an array of bytes.
    Bytes(Vec<u8>),
}

impl UnityValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            UnityValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Integer as seen by Unity (`fileID` etc.). `UInt` is truncated to
    /// `i64` as Unity serializes anchors as signed values.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            UnityValue::Int(v) => Some(*v),
            UnityValue::UInt(v) => i64::try_from(*v).ok().or(Some(*v as i64)),
            UnityValue::Float(v) if v.fract() == 0.0 => Some(*v as i64),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            UnityValue::Int(v) => Some(*v as f64),
            UnityValue::UInt(v) => Some(*v as f64),
            UnityValue::Float(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            UnityValue::Bool(b) => Some(*b),
            UnityValue::Int(v) => Some(*v != 0),
            UnityValue::UInt(v) => Some(*v != 0),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, UnityValue::Null)
    }
}

impl Default for UnityValue {
    fn default() -> Self {
        UnityValue::Null
    }
}

impl<'de> Deserialize<'de> for UnityValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let v = serde_json::Value::deserialize(deserializer)?;
        Ok(match v {
            serde_json::Value::Null => UnityValue::Null,
            serde_json::Value::Bool(b) => UnityValue::Bool(b),
            serde_json::Value::Number(n) => {
                if let Some(u) = n.as_u64() {
                    if let Ok(i) = i64::try_from(u) {
                        UnityValue::Int(i)
                    } else {
                        UnityValue::UInt(u)
                    }
                } else if let Some(i) = n.as_i64() {
                    UnityValue::Int(i)
                } else {
                    UnityValue::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => UnityValue::Str(s),
            serde_json::Value::Array(items) => {
                let bytes: Vec<u8> = items
                    .iter()
                    .filter_map(|i| i.as_u64().map(|n| n as u8))
                    .collect();
                if bytes.len() == items.len() {
                    UnityValue::Bytes(bytes)
                } else {
                    UnityValue::Null
                }
            }
            serde_json::Value::Object(_) => UnityValue::Null,
        })
    }
}

/// One node of a Unity YAML object tree.
///
/// Children are in document order — rendering back to YAML/`Debug` shows
/// the same key order as the source file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnityNode {
    /// Key from the source YAML mapping ("" for sequence items and the
    /// document root).
    pub name: String,
    #[serde(default, skip_serializing_if = "unity_tag_is_untagged")]
    pub tag: UnityTag,
    /// Value for leaf nodes. `Null` for maps/sequences: their content is in
    /// `children` only.
    #[serde(default, skip_serializing_if = "UnityValue::is_null")]
    pub value: UnityValue,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<UnityNode>,
    /// Internal marker used by the parser to distinguish mapping frames
    /// from sequence frames on the event stack. Not serialized.
    #[serde(skip)]
    pub(crate) is_map: bool,
}

fn unity_tag_is_untagged(t: &UnityTag) -> bool {
    matches!(t, UnityTag::Untagged)
}

impl UnityNode {
    /// Root node for an empty document body.
    pub fn root(name: impl Into<String>) -> Self {
        UnityNode {
            name: name.into(),
            is_map: true,
            ..Default::default()
        }
    }

    /// Attach children (builder style) for the `with_children` pattern
    /// used by the parser.
    pub(crate) fn with_children(mut self, children: Vec<UnityNode>) -> Self {
        self.children = children;
        self
    }

    /// Internal constructor the parser uses to flip the `is_map` marker.
    pub(crate) fn default_is_map(is_map: bool) -> Self {
        UnityNode {
            is_map,
            ..Default::default()
        }
    }

    /// Look up a child node by a path of keys, e.g.
    /// `node.get(&["m_Script"])` or `node.get(&["m_GameObject"])`.
    ///
    /// Returns `None` when any path element is missing.
    pub fn get<'a>(&'a self, path: &[&str]) -> Option<&'a UnityNode> {
        let mut cur = self;
        for key in path {
            cur = cur.children.iter().find(|c| c.name == *key)?;
        }
        Some(cur)
    }

    /// Convenience: direct child by name.
    pub fn child(&self, key: &str) -> Option<&UnityNode> {
        self.children.iter().find(|c| c.name == key)
    }

    /// Integer value at `path`, if the node exists and is a number scalar.
    pub fn int(&self, path: &[&str]) -> Option<i64> {
        self.get(path).and_then(|n| n.value.as_i64())
    }

    /// String value at `path`, if the node exists and is a string scalar.
    pub fn str(&self, path: &[&str]) -> Option<&str> {
        self.get(path).and_then(|n| n.value.as_str())
    }

    /// Float value at `path` (Unity serializes `float`/`double` as decimals,
    /// ints are upgraded transparently).
    pub fn float(&self, path: &[&str]) -> Option<f64> {
        self.get(path).and_then(|n| n.value.as_f64())
    }

    /// Iterate over `(name, node)` pairs in document order.
    pub fn children_iter(&self) -> impl Iterator<Item = (&str, &UnityNode)> {
        self.children.iter().map(|c| (c.name.as_str(), c))
    }

    /// Number of direct children.
    pub fn len(&self) -> usize {
        self.children.len()
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// Map a value node to its JSON-scalar equivalent.
    pub fn scalar(&self) -> &UnityValue {
        &self.value
    }
}

/// Iterator helpers exposed for stream consumers.
pub struct TypeConversions;

impl TypeConversions {
    /// Build a `UnityNode` from a leaf scalar.
    pub fn leaf(name: impl Into<String>, v: UnityValue) -> UnityNode {
        UnityNode {
            name: name.into(),
            value: v,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Convenience accessors used by the index/extraction code.

/// Read the child `key`'s value as i64 from `node`.
pub fn int(node: &UnityNode, key: &str) -> Option<i64> {
    node.child(key).and_then(|n| n.value.as_i64())
}

/// Read the child `key`'s value as f64 from `node`.
pub fn float(node: &UnityNode, key: &str) -> Option<f64> {
    node.child(key).and_then(|n| n.value.as_f64())
}

/// Direct children of a node.
pub fn node_children(node: &UnityNode) -> &[UnityNode] {
    &node.children
}

/// Number of children of a node's value (sequences and maps).
pub fn len(node: &UnityNode) -> usize {
    node.children.len()
}

/// Children of the child named `field`.
pub fn node_children_with_error<'a>(node: &'a UnityNode, field: &str) -> Option<&'a [UnityNode]> {
    node.child(field).map(|c| c.children.as_slice())
}

// ---------------------------------------------------------------------------
// Strongly-typed conversion helpers for common Unity shapes.

/// A `{fileID: N, guid: G, type: T}` Unity object reference ("pptr").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PPtr {
    #[serde(rename = "fileID")]
    pub file_id: i64,
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub guid: String,
    #[serde(default, rename = "type", skip_serializing_if = "is_zero")]
    pub type_id: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

impl PPtr {
    /// Null (`{fileID: 0}`) reference.
    pub fn is_null(&self) -> bool {
        self.file_id == 0 && self.guid.is_empty()
    }

    /// Extract from a node that holds a pptr shape (children `fileID`,
    /// `guid`, `type`). Returns `None` when no `fileID` child exists.
    pub fn from_node(node: &UnityNode) -> Option<PPtr> {
        let file_id = int(node, "fileID")?;
        Some(PPtr {
            file_id,
            guid: node
                .child("guid")
                .and_then(|n| n.value.as_str().map(str::to_string))
                .unwrap_or_default(),
            type_id: int(node, "type").unwrap_or(0),
        })
    }
}

/// `{x, y, z}` vector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vector3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vector3 {
    pub fn from_node(node: &UnityNode) -> Option<Vector3> {
        Some(Vector3 {
            x: float(node, "x")?,
            y: float(node, "y")?,
            z: float(node, "z")?,
        })
    }
}

// ---------------------------------------------------------------------------
// Span-indexed map used by `compact` for deduplication of repeated children
// sharing the same name (e.g. a logic sequence that repeats `m_Bones`).
// Maps `name` → list of node indices (preserving insertion order).

pub(crate) type NameIndex = IndexMap<String, Vec<usize>>;

pub(crate) fn build_name_index(children: &[UnityNode]) -> NameIndex {
    let mut index: NameIndex = IndexMap::new();
    for (i, c) in children.iter().enumerate() {
        index.entry(c.name.clone()).or_default().push(i);
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_str;

    #[test]
    fn node_lookup_paths() {
        let src = "--- !u!21 &2100000\nMaterial:\n  m_Name: test\n  m_SavedProperties:\n    m_Floats:\n      _Glossiness: 0.5\n";
        let file = parse_str(src, "t.mat").expect("parse Material");
        let obj = file.documents[0].as_object().unwrap();
        let m = &obj.data;
        // Unity wraps fields inside a single root key matching the class name.
        assert_eq!(m.str(&["Material", "m_Name"]), Some("test"));
        assert_eq!(
            m.float(&["Material", "m_SavedProperties", "m_Floats", "_Glossiness"]),
            Some(0.5)
        );
    }

    #[test]
    fn pptr_roundtrip() {
        let src =
            "--- !u!114 &1\nMonoBehaviour:\n  m_Script: {fileID: 11500000, guid: ab cd, type: 3}\n";
        let file = parse_str(src, "t.prefab").expect("parse MonoBehaviour");
        let s = file.documents[0]
            .as_object()
            .unwrap()
            .data
            .get(&["MonoBehaviour", "m_Script"])
            .unwrap();
        let p = PPtr::from_node(s).unwrap();
        assert_eq!(p.file_id, 11_500_000);
        assert_eq!(p.guid, "ab cd");
        assert_eq!(p.type_id, 3);
    }
}
