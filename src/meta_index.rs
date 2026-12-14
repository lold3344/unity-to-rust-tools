//! Text-based GUID → path index (no SQLite).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::error::Result;
use crate::guid::guid_from_meta_text;

/// Index of `.meta` files; maps GUID to asset path.
#[derive(Debug, Clone, Default)]
pub struct GuidIndex {
    pub entries: HashMap<String, PathBuf>,
}

/// Query-ready summary.
#[derive(Debug, Clone, serde::Serialize)]
pub struct QuerySummary {
    pub total: usize,
    pub matches: Vec<MatchEntry>,
}

/// One match entry.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MatchEntry {
    pub guid: String,
    pub path: PathBuf,
}

/// Build a GUID index by walking the `Assets` tree.
pub fn build_guids(root: &Path) -> Result<GuidIndex> {
    let mut entries = HashMap::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        if ext.as_deref() != Some("meta") {
            continue;
        }
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => continue,
        };
        if let Some(guid) = guid_from_meta_text(&text) {
            // Strip `.meta` from the path to get the asset path.
            let asset_path = path.with_extension("");
            entries.insert(guid, asset_path);
        }
    }
    Ok(GuidIndex { entries })
}

/// Look up a GUID.
pub fn query(index: &GuidIndex, guid: Option<&str>) -> QuerySummary {
    let total = index.entries.len();
    let matches: Vec<MatchEntry> = match guid {
        Some(g) => index
            .entries
            .iter()
            .filter(|(k, _)| k.starts_with(g))
            .map(|(k, v)| MatchEntry {
                guid: k.clone(),
                path: v.clone(),
            })
            .collect(),
        None => index
            .entries
            .iter()
            .map(|(k, v)| MatchEntry {
                guid: k.clone(),
                path: v.clone(),
            })
            .collect(),
    };
    QuerySummary { total, matches }
}
