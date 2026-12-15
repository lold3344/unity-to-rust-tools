//! `unity-parse`: a library and CLI (`unity-parse`) for reading Unity project
//! asset files and turning them into JSON that AI agents, importers and
//! migration tools can consume directly.
//!
//! Supported extensions (case-insensitive): `.prefab`, `.asset`, `.meta`,
//! `.unity`, `.renderTexture`, `.anim`, `.texture2D`, `.mat`,
//! `.physicMaterial`, `.overrideController`, `.flare`.
//!
//! Key properties:
//! - Tolerant of partially corrupt Unity YAML: a document header error becomes
//!   an error record in the output; the remaining documents still parse.
//! - [`compact`] offers a token-cheap view for LLM agents: per-object name +
//!   type signature and on-demand sub-tree extraction.
//! - [`index_db`] maintains an incremental SQLite index of GUIDs and
//!   local `fileID` references, queryable in parallel without file locks.
//! - [`meta_index`] maintains a fast text `guid → path` index (no SQLite).
//!
//! Start from [`parse_file`] (one asset to JSON), [`load_document`] /
//! [`stream_scripts`] (typed access), or the `unity-parse` CLI documented in
//! the crate README (`parse | parse-stdin | scan | index | guids | schema`).

pub mod class_names;
pub mod compact;
pub mod error;
pub mod guid;
pub mod index_db;
pub mod meta_index;
pub mod model;
pub mod parse;
pub mod stream;
pub mod values;

pub use class_names::{class_name, classify_extension, AssetExtension};
pub use compact::{
    compact_document, generate_schema, make_clip, parse_path, CompactObject, CompactSummary,
};
pub use error::{Error, Fatal, Location, ParseError, Result, ScanIssue};
pub use guid::{guid_from_meta_text, parse_file_ids, FileIds, NAME_KEY, SELF_GUID_KEY};
pub use index_db::{
    parse_to_sqlite, query_script_guids, AssetRow, FileRow, GuidRow, IndexDb, ObjectRow, RefRow,
    INDEX_DB_FILENAME, INDEX_DB_VERSION, INDEX_FILES_SUFFIX,
};
pub use meta_index::{build_guids, GuidIndex, QuerySummary};
pub use model::{
    anchor_line, Document, FileData, MetaInfo, MonoScriptRef, Object, ObjectFilter,
    ObjectListEntry, ScanStats,
};
pub use parse::{
    parse_bytes, parse_bytes_with_policy, parse_file, parse_file_with_policy, parse_meta_file,
    parse_str, parse_str_full, parse_str_with_policy, FileParser, HugePolicy, ParseOptions,
    ParseReport,
};
pub use stream::{
    extract_mono_script_pptrs, is_meta_entry, load_document, resolve_script_guid, stream_documents,
    stream_scripts, LoadOpts, ObjectParse,
};
pub use values::{
    float, int, len, node_children, node_children_with_error, PPtr, TypeConversions, UnityNode,
    UnityTag, UnityValue, Vector3,
};
