//! Data model produced by parsing.
//!
//! Field naming follows Unity's YAML (`m_Name`, `fileID`, `guid`) so JSON
//! output matches what an agent or an importer sees in the source files.
//!
//! Everything is `Serialize`/`Deserialize`. [`FileData`] is the top-level
//! result of parsing one asset; [`Document`] covers a single `--- !u!...`
//! YAML document (or a recoverable parse error). Maps preserve document
//! order, which keeps output stable for diffing.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::values::UnityNode;

/// Field added to every JSON document emitted by this crate. Lets consumers
/// identify the emitter, and tells LLM consumers where to learn the format
/// contract (the `schema` subcommand).
pub const TOOL_NAME: &str = "unity-parse";
pub const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Subcommand which prints the machine-readable output schema.
pub const SCHEMA_COMMAND: &str = "unity-parse schema";

/// Provenance block included in every command's JSON output.
///
/// Construct with `Meta::default()` / `Meta` literal — values are the
/// compile-time crate constants above.
#[derive(Debug, Clone)]
pub struct Meta {
    pub tool: &'static str,
    pub tool_version: &'static str,
    /// Command to run to obtain the full output schema + field docs.
    pub schema_command: &'static str,
}

impl Default for Meta {
    fn default() -> Self {
        Meta {
            tool: TOOL_NAME,
            tool_version: TOOL_VERSION,
            schema_command: SCHEMA_COMMAND,
        }
    }
}

impl Serialize for Meta {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = serializer.serialize_map(Some(3))?;
        m.serialize_entry("tool", self.tool)?;
        m.serialize_entry("toolVersion", self.tool_version)?;
        m.serialize_entry("schemaCommand", self.schema_command)?;
        m.end()
    }
}

impl<'de> Deserialize<'de> for Meta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        // Round-trip keeps only the constant values; the source values are
        // authoritative and intentionally not configurable.
        let _ = serde_json::Value::deserialize(deserializer)?;
        Ok(Meta::default())
    }
}

/// Top-level parse result for one file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileData {
    /// Path as given to the parser (not canonicalized).
    pub file: String,
    /// Extension of `file`, lowercase, e.g. `"prefab"`.
    pub extension: String,
    #[serde(flatten)]
    pub meta: Meta,
    /// True when any document in `documents` is an error record.
    pub has_errors: bool,
    /// Contents of the adjacent `.meta` file (filled by
    /// [`crate::parse_meta_file`]; empty for `parse_str`/`parse_bytes`).
    #[serde(default, skip_serializing_if = "MetaInfo::is_empty")]
    pub meta_info: MetaInfo,
    /// One entry per `--- !u!` document (in order) or per recoverable error.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<Document>,
}

impl FileData {
    pub fn new(file: impl Into<String>, extension: &str) -> Self {
        FileData {
            file: file.into(),
            extension: extension.to_string(),
            meta: Meta::default(),
            has_errors: false,
            meta_info: MetaInfo::default(),
            documents: Vec::new(),
        }
    }

    /// True when every parsed document is an error record (scene-level
    /// failure). Never true when `documents` is empty.
    pub fn all_documents_failed(&self) -> bool {
        !self.documents.is_empty() && self.documents.iter().all(Document::is_error)
    }
}

/// A single `--- !u!<class> &<anchor>` YAML document, or a recoverable
/// error record for a document that could not be parsed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Document {
    Object(Object),
    Error(ParseError),
}

impl Document {
    pub fn is_error(&self) -> bool {
        matches!(self, Document::Error(_))
    }

    /// Anchor id of the document, or `None` for error records whose header
    /// was unrecoverable.
    pub fn anchor(&self) -> Option<i64> {
        match self {
            Document::Object(o) => Some(o.anchor),
            Document::Error(e) if e.anchor >= 0 => Some(e.anchor),
            Document::Error(_) => None,
        }
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Document::Object(o) => Some(o),
            Document::Error(_) => None,
        }
    }
}

/// Error record occupying the position of a document that failed to parse.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseError {
    pub error: String,
    /// `-1` when the document header itself was corrupt and no anchor id
    /// could be recovered.
    pub anchor: i64,
    /// 1-based line number of the `--- !u!` header in the source file.
    pub line: usize,
}

/// One successfully parsed object document.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Object {
    /// Unity class name, e.g. `"GameObject"`. Unknown class ids keep the
    /// `Class_<id>` fallback from [`crate::class_names::class_name_owned`].
    pub object_name: String,
    /// `fileID` anchor (the `&123456` part of the document header).
    pub anchor: i64,
    /// 1-based line of the document's `--- !u!` header.
    pub line: usize,
    /// Root node of the object body: `name` is the Unity type name from the
    /// first YAML mapping key (`GameObject`, `AnimationClip`, ...), `value`
    /// is that key's value and `children` are the body fields in document
    /// order. `UnityNode::get(&["m_Name"])` reaches nested fields.
    pub data: UnityNode,
}

/// Contents of an adjacent `.meta` file (normalized subset).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetaInfo {
    /// Asset GUID; empty when the `.meta` is missing or has no `guid:` key.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub guid: String,
    /// Name of the importer mapping, e.g. `"MonoImporter"` —
    /// identifies the asset's importer kind.
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub importer: String,
    /// `mainObjectFileID` from `NativeFormatImporter` (0 when absent).
    #[serde(default, skip_serializing_if = "crate::stream::is_zero_fileid")]
    pub main_object_file_id: i64,
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub asset_bundle_name: String,
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub asset_bundle_variant: String,
}

impl MetaInfo {
    pub fn is_empty(&self) -> bool {
        self.guid.is_empty()
            && self.importer.is_empty()
            && self.main_object_file_id == 0
            && self.asset_bundle_name.is_empty()
            && self.asset_bundle_variant.is_empty()
    }
}

/// A MonoScript reference extracted from a `MonoBehaviour.m_Script` pptr.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonoScriptRef {
    pub file_id: i64,
    pub guid: String,
}

/// Statistics accumulated while scanning one project tree.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    pub files_seen: usize,
    pub files_parsed: usize,
    pub objects: usize,
    pub object_errors: usize,
    pub file_errors: usize,
}

/// Filter parameters accepted by listing/diff queries.
#[derive(Debug, Clone, Default)]
pub struct ObjectFilter {
    /// Restrict to these class names (Unity class names, e.g. `GameObject`).
    pub kinds: Vec<String>,
}

/// A lightweight per-object listing row (file + anchor + name).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectListEntry {
    pub file: String,
    #[serde(rename = "fileID")]
    pub file_id: i64,
    pub name: String,
}

/// Helper: the "anchor line" used for stable sorting of documents that
/// never anchored (corrupt headers fall to the end).
pub fn anchor_line(document_line: usize) -> i64 {
    document_line as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untagged_document_serializes_cleanly() {
        let err = Document::Error(ParseError {
            error: "bad".into(),
            anchor: -1,
            line: 3,
        });
        let json = serde_json::to_string(&err).unwrap();
        assert!(json.contains("\"error\":\"bad\""));
        assert!(!json.contains("Object"));
    }

    #[test]
    fn meta_info_skipped_when_empty() {
        let mut f = FileData::new("x.prefab", "prefab");
        let json = serde_json::to_string(&f).unwrap();
        assert!(!json.contains("metaInfo"));
        f.meta_info.guid = "abc".into();
        let json = serde_json::to_string(&f).unwrap();
        assert!(json.contains("metaInfo"));
    }
}
