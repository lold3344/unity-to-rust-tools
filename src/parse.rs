//! Core Unity YAML parser: file -> model conversion.
//
use std::path::{Path, PathBuf};

use crate::class_names::{class_name_owned, classify_extension, AssetExtension};
use crate::error::{Error, Result};
use crate::guid::guid_from_meta_text;
use crate::model::{Document, FileData, MetaInfo, Object};
use crate::values::{UnityNode, UnityValue};

/// Policy for byte fields that exceed a length threshold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HugePolicy {
    /// Emit full bytes to the JSON output.
    Keep,
    /// Replace the bytes with a compact descriptor.
    #[default]
    Summarize,
}

/// Parse-time options.
#[derive(Debug, Clone)]
pub struct ParseOptions {
    /// Policy for large binary values in `data`/mesh/text fields.
    pub huge_policy: HugePolicy,
    /// Byte threshold after which `huge_policy` applies.
    pub huge_threshold: usize,
    /// Try to recover from a corrupt document by skipping to the next
    /// `--- !u!` header instead of aborting the file.
    pub tolerant: bool,
    /// Maximum UTF-8 input size accepted by the parser.
    pub max_input_bytes: usize,
}

impl Default for ParseOptions {
    fn default() -> Self {
        ParseOptions {
            huge_policy: HugePolicy::Summarize,
            huge_threshold: 1024,
            tolerant: true,
            max_input_bytes: 256 * 1024 * 1024,
        }
    }
}

/// Report produced by parsing one file in tolerant mode.
#[derive(Debug, Default)]
pub struct ParseReport {
    /// Number of documents recovered after an error.
    pub recovered_after_error: usize,
}

/// Parse a whole file from disk, merging `.meta` information when present.
pub fn parse_file(path: impl AsRef<Path>) -> Result<FileData> {
    parse_file_with_policy(path, &ParseOptions::default())
}

/// Same as [`parse_file`], but with caller-controlled options.
pub fn parse_file_with_policy(path: impl AsRef<Path>, opts: &ParseOptions) -> Result<FileData> {
    let path = path.as_ref();
    let asset_ext = classify_extension(path).ok_or_else(|| Error::unsupported_extension(path))?;
    let size = std::fs::metadata(path)
        .map_err(|e| Error::io(path, e))?
        .len();
    if size > opts.max_input_bytes as u64 {
        return Err(Error::parse(
            format!(
                "input size {} exceeds configured limit {}",
                size, opts.max_input_bytes
            ),
            1,
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    let mut file = parse_bytes_with_policy(&bytes, path.display().to_string(), asset_ext, opts)?;
    if asset_ext == AssetExtension::Meta {
        file.meta_info = parse_meta_text(
            std::str::from_utf8(&bytes).map_err(|_| Error::invalid_utf8(path.to_path_buf()))?,
        );
    } else {
        file.meta_info = parse_meta_sidecar(path);
    }
    Ok(file)
}

/// Parse a `.meta` file's text directly.
pub fn parse_meta_text(text: &str) -> MetaInfo {
    let mut info = MetaInfo {
        guid: guid_from_meta_text(text).unwrap_or_default(),
        ..MetaInfo::default()
    };
    // Cheap line-scan for the remaining root-level keys (importer name +
    // mainObjectFileID); .meta files are tiny, so a YAML parse would be
    // overkill and still needs a second pass for the importer-name key.
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("mainObjectFileID:") {
            if let Ok(n) = rest.trim().parse::<i64>() {
                info.main_object_file_id = n;
            }
        } else if line.ends_with("Importer:") && !line.starts_with(' ') && !line.starts_with('\t') {
            info.importer = line.trim_end_matches(':').trim().to_string();
        }
    }
    info
}

/// Read the adjacent `.meta` file (`path` + `.meta`). Empty on missing.
pub fn parse_meta_sidecar(path: &Path) -> MetaInfo {
    let meta_path = sidecar_meta_path(path);
    match std::fs::read_to_string(&meta_path) {
        Ok(text) => parse_meta_text(&text),
        Err(_) => MetaInfo::default(),
    }
}

fn sidecar_meta_path(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_os_string();
    p.push(".meta");
    PathBuf::from(p)
}

// ---------------------------------------------------------------------------
// Bytes parsing
// ---------------------------------------------------------------------------

/// Parse Unity YAML from raw bytes with caller options.
pub fn parse_bytes_with_policy(
    bytes: &[u8],
    file: String,
    asset_ext: AssetExtension,
    opts: &ParseOptions,
) -> Result<FileData> {
    if bytes.len() > opts.max_input_bytes {
        return Err(Error::parse(
            format!(
                "input size {} exceeds configured limit {}",
                bytes.len(),
                opts.max_input_bytes
            ),
            1,
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::invalid_utf8(PathBuf::from(&file)))?;
    parse_str_with_policy(text, file, asset_ext, opts)
}

/// Parse Unity YAML from `&str` with caller options (main entry).
pub fn parse_str_with_policy(
    text: &str,
    file: String,
    asset_ext: AssetExtension,
    opts: &ParseOptions,
) -> Result<FileData> {
    if text.len() > opts.max_input_bytes {
        return Err(Error::parse(
            format!(
                "input size {} exceeds configured limit {}",
                text.len(),
                opts.max_input_bytes
            ),
            1,
        ));
    }
    let ext_str = asset_ext.as_str();
    let mut f = FileData::new(file, ext_str);
    let docs = parse_documents(text, asset_ext, opts)?;
    f.has_errors = docs.iter().any(Document::is_error);
    f.documents = docs;
    Ok(f)
}

/// Convienence wrappers around the full options-taking entry points.
pub fn parse_str_full(text: &str, file: String, asset_ext: AssetExtension) -> Result<FileData> {
    parse_str_with_policy(text, file, asset_ext, &ParseOptions::default())
}

/// Convenience 2-arg entry: parses Unity YAML using the file-name extension.
pub fn parse_str(text: &str, file: &str) -> Result<FileData> {
    let asset_ext = crate::class_names::classify_extension(std::path::Path::new(file))
        .ok_or_else(|| Error::unsupported_extension(std::path::Path::new(file)))?;
    parse_str_with_policy(text, file.to_string(), asset_ext, &ParseOptions::default())
}

/// Convienence wrapper around [`parse_bytes_with_policy`].
pub fn parse_bytes(bytes: &[u8], file: String, asset_ext: AssetExtension) -> Result<FileData> {
    parse_bytes_with_policy(bytes, file, asset_ext, &ParseOptions::default())
}

/// Parse a `.meta` file's text (matches `Model.MetaInfo` normalization).
///
/// `.meta` files are plain YAML without `--- !u!` headers; this extracts
/// the normalized subset and, for convenience, returns the tree as well.
pub fn parse_meta_file(text: &str) -> Result<MetaInfo> {
    Ok(parse_meta_text(text))
}

/// Builder-style entry point mirroring the naming used by the CLI.
#[derive(Debug, Clone, Default)]
pub struct FileParser {
    opts: ParseOptions,
}

impl FileParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tolerated(mut self, yes: bool) -> Self {
        self.opts.tolerant = yes;
        self
    }

    pub fn huge_policy(mut self, policy: HugePolicy) -> Self {
        self.opts.huge_policy = policy;
        self
    }

    pub fn parse_path(&self, path: &Path) -> Result<FileData> {
        parse_file_with_policy(path, &self.opts)
    }

    pub fn parse_text(&self, text: &str, name: String, ext: AssetExtension) -> Result<FileData> {
        parse_str_with_policy(text, name, ext, &self.opts)
    }
}

fn parse_documents(
    text: &str,
    asset_ext: AssetExtension,
    opts: &ParseOptions,
) -> Result<Vec<Document>> {
    if asset_ext == AssetExtension::Meta {
        return parse_meta_documents(text, opts);
    }
    parse_unity_yaml_documents(text, opts)
}

// ---------------------------------------------------------------------------
// Unity YAML document parsing (everything except .meta)
// ---------------------------------------------------------------------------

fn parse_unity_yaml_documents(text: &str, opts: &ParseOptions) -> Result<Vec<Document>> {
    let mut docs = Vec::new();
    for chunk in split_documents(text, opts.tolerant) {
        match parse_one_document(&chunk.text, chunk.line) {
            Ok(doc) => {
                docs.push(doc);
            }
            Err(e) => {
                if !opts.tolerant {
                    return Err(e);
                }
                docs.push(Document::Error(crate::model::ParseError {
                    error: e.to_string(),
                    anchor: -1,
                    line: chunk.line,
                }));
            }
        }
    }
    if docs.is_empty() && text.trim().is_empty() {
        // Unity sometimes writes empty asset files; this is not Unity YAML.
        return Err(Error::NotUnityYaml {
            path: PathBuf::new(),
        });
    }
    Ok(docs)
}

fn split_documents(text: &str, _tolerant: bool) -> Vec<DocChunk> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_line = 1usize;
    let mut line = 1usize;
    for l in text.lines() {
        // Skip YAML directives (`%YAML`, `%TAG`) — they aren't documents.
        if l.starts_with('%') {
            line += 1;
            continue;
        }
        if l == "---" || l.starts_with("--- ") {
            if !cur.is_empty() {
                out.push(DocChunk {
                    text: std::mem::take(&mut cur),
                    line: cur_line,
                });
            }
            // Keep Unity headers as document starts. A plain YAML `---` is
            // retained inside the chunk so the parser can reject a second root.
            if l.starts_with("--- ") {
                cur = String::from(l);
                cur.push('\n');
                cur_line = line;
            } else {
                if cur.trim().is_empty() {
                    cur_line = line;
                }
                cur.push_str(l);
                cur.push('\n');
            }
        } else {
            cur.push_str(l);
            cur.push('\n');
        }
        line += 1;
    }
    if !cur.trim().is_empty() {
        out.push(DocChunk {
            text: cur,
            line: cur_line,
        });
    }
    out
}

struct DocChunk {
    text: String,
    line: usize,
}

fn parse_one_document(text: &str, doc_line: usize) -> Result<Document> {
    // Parse header to extract class_id; the body is fed to the YAML
    // parser whole (keeping line 0 as `---`).
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("").trim();
    let (class_id, anchor) = parse_doc_header(first, doc_line)?;

    // The body starts after the `--- !u!...` line. Strip trailing
    // whitespace from the end so the YAML parser doesn't see a phantom
    // final document.
    let body_lines: Vec<&str> = text.lines().skip(1).collect();
    let body = body_lines.join("\n");
    // Strip a single trailing "---" at EOF that some Unity writers append
    // (scene terminator) so we don't try to parse a null document.
    let body = body.trim_end();
    let object_name = class_name_owned(class_id as i64);
    if body.trim().is_empty() {
        return Err(Error::parse("empty Unity document body".into(), doc_line));
    }
    if body.lines().any(|line| {
        line.split_once(':')
            .is_some_and(|(_, value)| value.trim_start().starts_with('*'))
    }) {
        return Err(Error::parse(
            "YAML aliases are unsupported".into(),
            doc_line,
        ));
    }
    let docs = yaml_rust2::YamlLoader::load_from_str(body)
        .map_err(|e| Error::parse(format!("YAML: {}", e), doc_line))?;
    if docs.len() != 1 {
        return Err(Error::parse(
            format!(
                "expected one YAML root in Unity document, found {}",
                docs.len()
            ),
            doc_line,
        ));
    }
    let yaml_rust2::Yaml::Hash(root) = &docs[0] else {
        return Err(Error::parse(
            "expected a Unity class mapping".into(),
            doc_line,
        ));
    };
    if root.len() != 1
        || !root
            .values()
            .next()
            .is_some_and(|value| matches!(value, yaml_rust2::Yaml::Hash(_)))
    {
        return Err(Error::parse(
            "expected one Unity class with mapping fields".into(),
            doc_line,
        ));
    }
    let data = yaml_to_unity_node(&docs[0])?;
    Ok(Document::Object(Object {
        object_name,
        anchor,
        line: doc_line,
        data,
    }))
}

fn parse_doc_header(header: &str, line: usize) -> Result<(u32, i64)> {
    // Header grammar: `--- !u!<class> &<anchor> stripped` (stripped optional).
    let rest = header
        .strip_prefix("--- !u!")
        .ok_or_else(|| Error::bad_header(line, header.to_string()))?;
    let (class_s, rest) = rest
        .split_once('&')
        .ok_or_else(|| Error::bad_header(line, header.to_string()))?;
    let class_id = class_s
        .trim()
        .parse::<u32>()
        .map_err(|_| Error::bad_header(line, header.to_string()))?;
    let anchor_s = rest.trim().trim_end_matches("stripped").trim();
    let anchor = anchor_s
        .parse::<i64>()
        .map_err(|_| Error::bad_header(line, header.to_string()))?;
    Ok((class_id, anchor))
}

// ---------------------------------------------------------------------------
// .meta parsing (plain YAML, no `--- !u!` headers)
// ---------------------------------------------------------------------------

fn parse_meta_documents(text: &str, _opts: &ParseOptions) -> Result<Vec<Document>> {
    // `.meta` is a single YAML mapping without Unity headers.
    // We represent it as one artificial document with class_id 0 (no class)
    // and anchor 0; consumers read the tree nodes directly.
    let docs = yaml_rust2::YamlLoader::load_from_str(text)
        .map_err(|e| Error::parse(format!("YAML: {}", e), 1))?;
    if docs.len() > 1 {
        return Err(Error::parse(
            format!("expected one YAML root in meta file, found {}", docs.len()),
            1,
        ));
    }
    let data = docs
        .first()
        .map(yaml_to_unity_node)
        .transpose()?
        .unwrap_or_else(|| UnityNode::root(""));
    Ok(vec![Document::Object(Object {
        object_name: "Meta".to_string(),
        anchor: 0,
        line: 1,
        data,
    })])
}

// ---------------------------------------------------------------------------
// yaml-rust2 Yaml -> UnityNode conversion
// ---------------------------------------------------------------------------

fn yaml_to_unity_node(y: &yaml_rust2::Yaml) -> Result<UnityNode> {
    use yaml_rust2::Yaml;
    let node = match y {
        Yaml::Real(s) => UnityNode {
            value: parse_real_scalar(s),
            ..UnityNode::default()
        },
        Yaml::String(s) => UnityNode {
            value: scalar_heuristic(s),
            ..UnityNode::default()
        },
        Yaml::Boolean(b) => UnityNode {
            value: UnityValue::Bool(*b),
            ..UnityNode::default()
        },
        Yaml::Integer(v) => UnityNode {
            value: UnityValue::Int(*v),
            ..UnityNode::default()
        },
        Yaml::Null => UnityNode::default(),
        Yaml::Array(items) => UnityNode {
            is_map: false,
            children: items
                .iter()
                .map(yaml_to_unity_node)
                .collect::<Result<_>>()?,
            ..UnityNode::default()
        },
        Yaml::Hash(map) => {
            let children = map
                .iter()
                .map(|(k, v)| {
                    let mut node = yaml_to_unity_node(v)?;
                    node.name = yaml_key_to_string(k);
                    Ok(node)
                })
                .collect::<Result<_>>()?;
            UnityNode {
                is_map: true,
                children,
                ..UnityNode::default()
            }
        }
        Yaml::Alias(id) => {
            return Err(Error::parse(
                format!("YAML aliases are unsupported (alias {id})"),
                1,
            ))
        }
        Yaml::BadValue => return Err(Error::parse("invalid YAML value".to_string(), 1)),
    };
    Ok(node)
}

fn yaml_key_to_string(k: &yaml_rust2::Yaml) -> String {
    use yaml_rust2::Yaml;
    match k {
        Yaml::String(s) => s.clone(),
        Yaml::Integer(v) => v.to_string(),
        Yaml::Real(s) => s.clone(),
        Yaml::Boolean(b) => b.to_string(),
        _ => String::new(),
    }
}

fn parse_real_scalar(s: &str) -> UnityValue {
    if matches!(
        s.to_ascii_lowercase().as_str(),
        ".inf" | "+.inf" | "-.inf" | ".nan" | "+.nan" | "-.nan"
    ) {
        return UnityValue::Str(s.to_string());
    }
    s.parse::<f64>()
        .map(UnityValue::Float)
        .unwrap_or_else(|_| UnityValue::Str(s.to_string()))
}

/// Best-effort numeric interpretation for plain YAML strings. Unity YAML
/// scalars come back from yaml-rust2 as `Yaml::String` when the untagged
/// form is ambiguous; treat obvious numbers/bools as numeric.
fn scalar_heuristic(s: &str) -> UnityValue {
    if s.is_empty() {
        return UnityValue::Null;
    }
    // Bools
    if s == "true" {
        return UnityValue::Bool(true);
    }
    if s == "false" {
        return UnityValue::Bool(false);
    }
    if s == "null" || s == "~" {
        return UnityValue::Null;
    }
    // Ints
    if let Ok(v) = s.parse::<i64>() {
        return UnityValue::Int(v);
    }
    // Preserve YAML special float spellings because JSON cannot represent them.
    if matches!(
        s.to_ascii_lowercase().as_str(),
        ".inf" | "+.inf" | "-.inf" | ".nan" | "+.nan" | "-.nan"
    ) {
        return UnityValue::Str(s.to_string());
    }
    // Floats (must contain `.`, `e`/`E` to avoid swallowing big ints).
    if (s.contains('.') || s.contains('e') || s.contains('E'))
        && !s.starts_with("0x")
        && !s.starts_with("0X")
    {
        if let Ok(v) = s.parse::<f64>() {
            return UnityValue::Float(v);
        }
    }
    UnityValue::Str(s.to_string())
}
