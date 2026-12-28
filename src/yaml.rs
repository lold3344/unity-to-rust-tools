use crate::Document;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

// Unity reuses the !u! directive across documents and permits a non-YAML
// "stripped" token. Split only on column-zero boundaries, before YAML decoding.
pub fn parse(text: &str) -> Result<Vec<Document>> {
    ensure!(!text.contains('\0'), "binary input; expected Unity text serialization");
    let mut docs = Vec::new();
    let mut ids = HashSet::new();
    let mut current = None;
    let mut offset = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if line.starts_with("---") && line[3..].starts_with(char::is_whitespace) {
            if let Some((header, number, start)) = current {
                docs.push(document(header, number, &text[start..offset], &mut ids)?);
            } else {
                ensure!(text[..offset].lines().all(|s| s.trim().is_empty() || s.starts_with(['%', '#'])),
                    "unexpected content before Unity header at line {}", i + 1);
            }
            current = Some((line, i + 1, offset + line.len()));
        }
        offset += line.len();
    }
    if let Some((header, number, start)) = current {
        docs.push(document(header, number, &text[start..], &mut ids)?);
    } else {
        let data = mapping(text, 0)?;
        let guid = data.get("guid").and_then(Value::as_str)
            .context("expected Unity header (--- !u!<class> &<fileID>) or .meta guid")?;
        ensure!(guid.len() == 32 && guid.bytes().all(|b| b.is_ascii_hexdigit()), "invalid .meta guid");
        docs.push(Document { class: "Meta".into(), class_id: None, file_id: None,
            stripped: false, line: 1, data: Value::Object(data) });
    }
    Ok(docs)
}

fn document(header: &str, line: usize, body: &str, ids: &mut HashSet<i64>) -> Result<Document> {
    let mut tokens = header.split_whitespace().skip(1);
    let class_id = tokens.next().and_then(|t| t.strip_prefix("!u!"))
        .and_then(|id| id.parse().ok()).with_context(|| format!("invalid class ID at line {line}"))?;
    let id: i64 = tokens.next().and_then(|t| t.strip_prefix('&'))
        .and_then(|id| id.parse().ok()).with_context(|| format!("invalid fileID at line {line}"))?;
    let stripped = match tokens.next() {
        None => false,
        Some("stripped") if tokens.next().is_none() => true,
        _ => bail!("invalid Unity header at line {line}"),
    };
    ensure!(ids.insert(id), "duplicate fileID {id} at line {line}");
    let root = mapping(body, line).with_context(|| format!("fileID {id}, header line {line}"))?;
    ensure!(root.len() == 1, "expected one Unity class after line {line}");
    let (class, data) = root
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("expected one Unity class after line {line}"))?;
    ensure!(data.is_object(), "expected fields for {class} after line {line}");
    Ok(Document { class, class_id: Some(class_id), file_id: Some(id.to_string()), stripped, line, data })
}

// Don't make the scanner tokenize tens of megabytes of inline mesh/texture
// bytes. Keep the line numbers intact and reattach the exact string by line.
fn hide_hex(text: &str) -> (Cow<'_, str>, HashMap<usize, &str>) {
    let mut hex = HashMap::new();
    let mut compact = String::new();
    let mut cursor = 0;
    let mut offset = 0;
    if text.len() >= 4096 {
        for (i, line) in text.split_inclusive('\n').enumerate() {
            if line.len() >= 4096 && let Some((key, value)) = line.split_once(": ")
                && matches!(key.trim(), "_typelessdata" | "m_IndexBuffer" | "m_Data" | "m_Heights" | "m_ID" | "m_SkeletonNameIDArray")
                && value.trim().bytes().all(|b| b.is_ascii_hexdigit())
            {
                hex.insert(i + 1, value.trim());
                compact.push_str(&text[cursor..offset + key.len() + 2]);
                compact.push_str("\"\"\n");
                cursor = offset + line.len();
            }
            offset += line.len();
        }
    }
    if cursor == 0 { return (Cow::Borrowed(text), hex); }
    compact.push_str(&text[cursor..]);
    (Cow::Owned(compact), hex)
}

fn mapping(text: &str, line_offset: usize) -> Result<Map<String, Value>> {
    let (text, mut hex) = hide_hex(text);
    let mut parser = Parser::new_from_str(&text);
    let mut next = || parser.next_token()
        .map(|(ev, mark)| (ev, mark.line() + line_offset))
        .map_err(|e| anyhow!("line {}, column {}: {}", e.marker().line() + line_offset, e.marker().col() + 1, e.info()));
    ensure!(next()?.0 == Event::StreamStart && next()?.0 == Event::DocumentStart, "empty YAML document");
    let mut take = || {
        let (mut ev, line) = next()?;
        if let Event::Scalar(s, _, _, _) = &mut ev && s.is_empty()
            && let Some(bytes) = hex.remove(&(line - line_offset)) {
            *s = bytes.to_owned();
        }
        Ok((ev, line))
    };
    let start = take()?;
    let Value::Object(result) = node(start, &mut take, "", 0)? else { bail!("expected a YAML mapping"); };
    ensure!(take()?.0 == Event::DocumentEnd && take()?.0 == Event::StreamEnd, "unexpected trailing YAML");
    ensure!(hex.is_empty(), "unconsumed inline hex data");
    Ok(result)
}

fn node((event, line): (Event, usize), next: &mut impl FnMut() -> Result<(Event, usize)>, key: &str, depth: usize) -> Result<Value> {
    ensure!(depth < 96, "YAML nesting too deep at line {line}");
    match event {
        Event::MappingStart(..) => {
            let mut obj = Map::new();
            loop {
                let (event, line) = next()?;
                if event == Event::MappingEnd { break; }
                let Event::Scalar(k, ..) = event else { bail!("expected scalar key at line {line}"); };
                ensure!(!obj.contains_key(&k), "duplicate key {k:?} at line {line}");
                let value = node(next()?, next, &k, depth + 1)?;
                obj.insert(k, value);
            }
            Ok(Value::Object(obj))
        }
        Event::SequenceStart(..) => {
            let mut array = Vec::new();
            loop {
                let token = next()?;
                if token.0 == Event::SequenceEnd { break; }
                array.push(node(token, next, "", depth + 1)?);
            }
            Ok(Value::Array(array))
        }
        Event::Scalar(s, TScalarStyle::Plain, _, None) => Ok(scalar(key, s)),
        Event::Scalar(s, ..) => Ok(Value::String(s)),
        _ => bail!("unexpected YAML event at line {line} (aliases are unsupported)"),
    }
}

// A plain Unity scalar isn't necessarily a number: all-digit GUIDs, names,
// fileIDs and little-endian hex arrays must survive a JSON/JS round trip.
fn scalar(key: &str, s: String) -> Value {
    if s.is_empty() || s.len() > 64 || key.ends_with("FileID") || matches!(key,
        "fileID" | "guid" | "Hash" | "m_Name" | "m_Text" | "m_TagString" | "m_EditorClassIdentifier"
        | "_typelessdata" | "m_IndexBuffer" | "m_VertexStreams" | "m_Heights" | "m_SkeletonNameIDArray"
        | "m_BoneNameHashes" | "m_RootMotionSkeletonIndexArray" | "m_OpeningTagArray" | "m_ClosingTagArray"
        | "path" | "attribute" | "propertyPath" | "userData" | "assetBundleName" | "assetBundleVariant")
        || (s.len() > 1 && s.starts_with('0') && s.as_bytes()[1].is_ascii_digit()) {
        return Value::String(s);
    }
    match s.as_str() {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        "-0" => return Value::from(-0.0),
        _ => {}
    }
    if s.contains(['.', 'e', 'E']) {
        if let Ok(n) = s.parse::<f64>() && n.is_finite() { return Value::from(n); }
    } else if let Ok(n) = s.parse::<i64>() && n.unsigned_abs() < 1 << 53 {
        return Value::from(n);
    }
    Value::String(s)
}
