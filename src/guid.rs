//! Unity GUID / fileID plumbing.
//!
//! Unity identifies assets by a 32-hex-char GUID stored in the sibling
//! `.meta` file, and objects inside a file by a numeric `fileID` anchor.
//! This module extracts GUIDs from `.meta` text and computes the set of
//! local `fileID`s a parsed file defines (so references can be resolved
//! locally before consulting the project-wide index).

/// Well-known key used for the file's own GUID inside extracted maps.
pub const SELF_GUID_KEY: &str = "__self_guid__";
/// Well-known key used for a document's name inside extracted maps.
pub const NAME_KEY: &str = "__name__";

/// Extract the `guid:` value from `.meta` file *text* (not path).
///
/// `.meta` is plain YAML with `guid: <32 hex chars>` near the top. A plain
/// line scan is used instead of a full YAML parse: `.meta` files are tiny
/// and the key always sits at document root level.
pub fn guid_from_meta_text(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim_end();
        if let Some(rest) = t.strip_prefix("guid:") {
            let g = rest.trim();
            if !g.is_empty() {
                return Some(g.to_string());
            }
        }
    }
    None
}

/// The set of `fileID`s defined by one parsed file, with convenience
/// lookups.
#[derive(Debug, Clone, Default)]
pub struct FileIds {
    /// `fileID` anchors defined by documents in the file (first occurrence
    /// wins if anchors collide — Unity never emits collisions, but corrupt
    /// files do).
    pub anchors: std::collections::HashSet<i64>,
    /// fileID of the "main" object: the first document of the file. In
    /// practice that's the main asset for single-object assets
    /// (.mat/.anim/...) and matches `mainObjectFileID` from the `.meta`.
    pub main_file_id: i64,
}

/// Compute the [`FileIds`] of a parsed document set.
///
/// `documents` is heterogeneous (objects + error records); error records
/// that recovered an anchor still contribute it, so a partially corrupt
/// file reports the full id set it declares.
pub fn parse_file_ids(documents: &[crate::model::Document]) -> FileIds {
    let mut out = FileIds::default();
    let mut first = None;
    for d in documents {
        if let Some(a) = d.anchor() {
            if first.is_none() {
                first = Some(a);
            }
            out.anchors.insert(a);
        }
    }
    out.main_file_id = first.unwrap_or(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_guid_extraction() {
        let m = "fileFormatVersion: 2\nguid: b80ba94e8f3de34438cc7e7ed83e6355\ntimeCreated: 1\n";
        assert_eq!(
            guid_from_meta_text(m).as_deref(),
            Some("b80ba94e8f3de34438cc7e7ed83e6355")
        );
        assert_eq!(guid_from_meta_text("fileFormatVersion: 2\n"), None);
        // trailing whitespace tolerated
        assert_eq!(guid_from_meta_text("guid: abc  \n").as_deref(), Some("abc"));
    }
}
