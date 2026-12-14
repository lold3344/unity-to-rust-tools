//! Streaming, typed access to parsed Unity YAML documents.

use std::path::Path;

use crate::error::Result;
use crate::model::{Document, FileData, Object};
use crate::values::{PPtr, UnityNode};

/// Parse stream options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadOpts {
    /// When true, skip documents whose class is not in `classes`.
    pub parse_selected_classes_only: bool,
}
impl Default for LoadOpts {
    fn default() -> Self {
        LoadOpts {
            parse_selected_classes_only: false,
        }
    }
}

/// A typed wrapper around one parsed object.
#[derive(Debug, Clone)]
pub struct ObjectParse {
    pub object: Object,
    pub documents: usize,
}

/// Load one document by (0-based) index.
pub fn load_document(data: &FileData, index: usize) -> Result<&Object> {
    match data.documents.get(index) {
        Some(Document::Object(o)) => Ok(o),
        _ => Err(crate::error::Error::Issues(vec![])),
    }
}

/// List all `MonoScript` fields (m_Script pptrs) from an object tree.
pub fn extract_mono_script_pptrs(object: &Object) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    visit(&object.data, &mut |node| {
        if let Some(pp) = PPtr::from_node(node) {
            if pp.type_id == 3 {
                out.push((pp.file_id, pp.guid));
            }
        }
    });
    out
}

/// Visit every node in the tree.
fn visit(node: &UnityNode, f: &mut dyn FnMut(&UnityNode)) {
    f(node);
    for child in node.children_iter() {
        visit(child.1, f);
    }
}

/// Resolve the script GUID for a given `fileID` in this file.
pub fn resolve_script_guid(file: &FileData, file_id: i64) -> Option<String> {
    for doc in &file.documents {
        let obj = doc.as_object()?;
        if obj.anchor != file_id {
            continue;
        }
        let pptr = obj.data.get(&["m_Script"]).and_then(PPtr::from_node)?;
        if pptr.type_id == 3 {
            return Some(pptr.guid);
        }
    }
    None
}

/// Stream only scripts (MonoBehaviour with `m_Script` pptr of type 3).
pub fn stream_scripts(file: &FileData) -> Vec<(i64, i64, String)> {
    let mut out = Vec::new();
    for doc in &file.documents {
        if let Document::Object(obj) = doc {
            if obj.object_name != "MonoBehaviour" {
                continue;
            }
            if let Some(pp) = obj.data.get(&["m_Script"]).and_then(PPtr::from_node) {
                if pp.type_id == 3 {
                    out.push((obj.anchor, pp.file_id, pp.guid));
                }
            }
        }
    }
    out
}

/// Iterator over all documents.
pub fn stream_documents(file: &FileData) -> Vec<&Document> {
    file.documents.iter().collect()
}

/// Heuristic: is `.meta` entry for this path.
pub fn is_meta_entry(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.eq_ignore_ascii_case("meta"))
        .unwrap_or(false)
}

/// Back-compat shim for `model.rs` regarding `mainObjectFileID` in
/// `MetaInfo`. `0` when the field is absent.
pub fn is_zero_fileid(v: &i64) -> bool {
    *v == 0
}
