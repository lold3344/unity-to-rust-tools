//! Compact view of parsed Unity assets for LLM/agent consumers.
//!
//! Provides a flattened, JSON-friendly summary with on-demand subtree
//! extraction ("clips") by path.

use serde::{Deserialize, Serialize};

use crate::model::{Document, FileData};
use crate::values::UnityNode;

/// Summary of one object document, ready for cheap LLM consumption.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactObject {
    pub anchor: i64,
    pub name: String,
    pub class_name: String,
    pub fields: Vec<String>,
}

/// Document-level compact summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactSummary {
    pub file: String,
    pub anchors: Vec<i64>,
    pub class_names: Vec<String>,
    pub objects: Vec<CompactObject>,
}

/// Extract a JSON sub-tree by a dot-separated path (e.g.
/// `m_Script.m_Enabled` or `Material.m_SavedProperties.m_Floats._Glossiness`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub anchor: i64,
    pub path: String,
    pub value: Option<serde_json::Value>,
}

/// Build a compact summary of parsed file data.
pub fn compact_document(data: &FileData, _anchors: &[i64]) -> CompactSummary {
    let mut anchors = Vec::new();
    let mut class_names = Vec::new();
    let mut objects = Vec::new();
    for doc in &data.documents {
        if let Document::Object(o) = doc {
            anchors.push(o.anchor);
            class_names.push(o.object_name.clone());
            let fields = o
                .data
                .children
                .iter()
                .flat_map(|root| root.children.iter())
                .map(|c| c.name.clone())
                .collect();
            let name = o
                .data
                .children
                .first()
                .and_then(|root| root.children.iter().find(|c| c.name == "m_Name"))
                .and_then(|c| c.value.as_str().map(str::to_string))
                .unwrap_or_default();
            objects.push(CompactObject {
                anchor: o.anchor,
                name,
                class_name: o.object_name.clone(),
                fields,
            });
        }
    }
    CompactSummary {
        file: data.file.clone(),
        anchors,
        class_names,
        objects,
    }
}

/// Generate a JSON schema description of the crate's output.
pub fn generate_schema() -> serde_json::Value {
    serde_json::json!({
        "tool": "unity-parse",
        "schemaCommand": "unity-parse schema",
        "document": {
            "type": "object",
            "properties": {
                "objectName": { "type": "string" },
                "anchor": { "type": "integer" },
                "line": { "type": "integer" },
                "data": { "type": "object" }
            }
        }
    })
}

/// Parse a dot-separated path into segments.
pub fn parse_path(path: &str) -> Vec<String> {
    path.split('.')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// Convert a UnityNode subtree into plain JSON.
fn node_to_json(node: &UnityNode) -> serde_json::Value {
    if !node.children.is_empty() {
        let is_map_like = node.is_map || !node.children.iter().all(|c| c.name.is_empty());
        if is_map_like {
            let mut map = serde_json::Map::new();
            for c in &node.children {
                map.insert(c.name.clone(), node_to_json(c));
            }
            return serde_json::Value::Object(map);
        }
        let arr: Vec<serde_json::Value> = node.children.iter().map(node_to_json).collect();
        return serde_json::Value::Array(arr);
    }
    match &node.value {
        crate::values::UnityValue::Null => serde_json::Value::Null,
        crate::values::UnityValue::Bool(b) => serde_json::Value::Bool(*b),
        crate::values::UnityValue::Int(v) => serde_json::Value::from(*v),
        crate::values::UnityValue::UInt(v) => serde_json::Value::from(*v),
        crate::values::UnityValue::Float(v) => serde_json::Value::from(*v),
        crate::values::UnityValue::Str(s) => serde_json::Value::String(s.clone()),
        crate::values::UnityValue::Bytes(b) => {
            serde_json::Value::Array(b.iter().map(|x| serde_json::Value::from(*x)).collect())
        }
    }
}

/// Extract a subtree from `data` following `path` segments.
pub fn make_clip(data: &UnityNode, path: &[&str]) -> Option<Clip> {
    let mut cur = data;
    for seg in path {
        cur = cur.children.iter().find(|c| c.name == *seg)?;
    }
    Some(Clip {
        anchor: 0,
        path: path.join("."),
        value: Some(node_to_json(cur)),
    })
}
