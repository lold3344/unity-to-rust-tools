use unity_parse::values::PPtr;
use unity_parse::{
    parse_file, parse_str, parse_str_with_policy, AssetExtension, Document, Object, ParseOptions,
    UnityNode,
};

/// Object bodies hold a single root node named after the class
/// (`Material:`, `GameObject:`); its children are the object's fields.
fn fields(obj: &Object) -> &UnityNode {
    obj.data
        .children
        .first()
        .expect("object body must have a class root node")
}

/// Parse `text` as a `.unity` file and return the successfully parsed
/// object documents (tolerant mode records failures as error documents).
fn parse_docs(text: &str) -> Vec<Object> {
    parse_str(text, "test.unity")
        .unwrap()
        .documents
        .into_iter()
        .filter_map(|d| match d {
            Document::Object(o) => Some(o),
            Document::Error(e) => panic!("unexpected error document: {}", e.error),
        })
        .collect()
}

#[test]
fn unity_ids_stripped_components_and_pointers() {
    let text = "%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!1 &9007199254740993\nGameObject:\n  m_Name: 0003\n  m_Component:\n  - component: {fileID: -42}\n--- !u!114 &-42 stripped\nMonoBehaviour:\n  m_GameObject: {fileID: 9007199254740993}\n  m_Nothing: {fileID: 0}\n  note: |\n    plain text\n";
    let docs = parse_docs(&text.replace('\n', "\r\n"));
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].anchor, 9007199254740993);
    // YAML scalar "0003" parses as the integer 3 (Unity emits it quoted when
    // the string matters; bare digits are numbers).
    assert_eq!(fields(&docs[0]).int(&["m_Name"]), Some(3));
    let d = &docs[1];
    assert_eq!(d.anchor, -42);
    assert_eq!(d.object_name, "MonoBehaviour");
    assert_eq!(fields(d).str(&["note"]), Some("plain text\n"));
    // Null pptr and real pptr through the typed accessor.
    let game = PPtr::from_node(fields(d).child("m_GameObject").unwrap()).unwrap();
    assert_eq!(game.file_id, 9007199254740993);
    assert!(!game.is_null());
    let nothing = PPtr::from_node(fields(d).child("m_Nothing").unwrap()).unwrap();
    assert!(nothing.is_null());
}

#[test]
fn configured_input_limit_rejects_string_and_byte_entry_points() {
    let options = ParseOptions {
        max_input_bytes: 4,
        ..ParseOptions::default()
    };
    let text_error =
        parse_str_with_policy("12345", "t.unity".into(), AssetExtension::Scene, &options)
            .unwrap_err();
    assert!(text_error
        .to_string()
        .contains("exceeds configured limit 4"));

    let bytes_error = unity_parse::parse_bytes_with_policy(
        b"12345",
        "t.unity".into(),
        AssetExtension::Scene,
        &options,
    )
    .unwrap_err();
    assert!(bytes_error
        .to_string()
        .contains("exceeds configured limit 4"));
}

#[test]
fn asset_import_and_hex_data_round_trip() {
    let bytes = "00ff0180".repeat(64);
    let text = format!(
        "--- !u!28 &28\nTexture2D:\n  m_Width: 32\n  m_Bias: -2e-3\n  _typelessdata: {bytes}\n"
    );
    let file = parse_str(&text, "t.texture2D").unwrap();
    let doc = file.documents[0].as_object().unwrap();
    let f = fields(doc);
    assert_eq!(f.int(&["m_Width"]), Some(32));
    assert_eq!(f.float(&["m_Bias"]), Some(-0.002));
    // Hex blob stays text in the tree; the caller decides to decode it.
    let hex = f.str(&["_typelessdata"]).unwrap();
    assert_eq!(hex.len(), 64 * 8);
    assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn multiple_yaml_roots_in_one_unity_document_are_reported_without_losing_later_documents() {
    let text = concat!(
        "--- !u!1 &1\n",
        "GameObject:\n  m_Name: first\n",
        "---\n",
        "GameObject:\n  m_Name: unexpected-second-root\n",
        "--- !u!1 &2\n",
        "GameObject:\n  m_Name: last\n",
    );
    let file = parse_str(text, "t.unity").unwrap();
    assert_eq!(file.documents.len(), 3);
    assert_eq!(file.documents[0].as_object().unwrap().anchor, 1);
    let error = match &file.documents[1] {
        Document::Error(error) => error,
        Document::Object(_) => panic!("multiple roots should produce an error record"),
    };
    assert!(!error.error.is_empty());
    assert_eq!(file.documents[2].as_object().unwrap().anchor, 2);
    assert!(file.has_errors);
}

#[test]
fn malformed_headers_become_error_documents_not_panics() {
    // Tolerant mode: a bad document header must not abort the whole file.
    let text = "--- !u!1 &1\nGameObject:\n  m_Name: ok\n--- !u!2 &xx\nCamera: {}\n";
    let file = parse_str(text, "t.unity").unwrap();
    assert_eq!(file.documents.len(), 2);
    assert!(file.documents[0].as_object().is_some());
    assert!(file.documents[1].is_error());
    assert!(file.has_errors);
}

#[test]
fn generated_header_mutations_preserve_valid_neighbors_and_line_numbers() {
    for bad_header in [
        "--- !u!x &bad",
        "--- !u!1",
        "--- !u!999999999999999999999 &7",
    ] {
        let text = format!(
            "--- !u!1 &10\r\nGameObject:\r\n  m_Name: before\r\n{bad_header}\r\nGameObject:\r\n  m_Name: corrupt\r\n--- !u!1 &20\r\nGameObject:\r\n  m_Name: after\r\n"
        );
        let file = parse_str(&text, "generated.unity").unwrap();
        assert_eq!(file.documents.len(), 3, "{bad_header}");
        assert_eq!(file.documents[0].as_object().unwrap().anchor, 10);
        let error = match &file.documents[1] {
            Document::Error(error) => error,
            Document::Object(_) => panic!("mutated header should be an error record"),
        };
        assert_eq!(error.line, 4);
        assert_eq!(file.documents[2].as_object().unwrap().anchor, 20);
    }
}

#[test]
fn malformed_yaml_body_is_recorded_and_later_documents_are_recovered() {
    let text = concat!(
        "--- !u!1 &1\n",
        "GameObject:\n  m_Name: [unterminated\n",
        "--- !u!1 &2\n",
        "GameObject:\n  m_Name: recovered\n",
    );
    let file = parse_str(text, "t.unity").unwrap();
    assert_eq!(file.documents.len(), 2);
    assert!(file.documents[0].is_error());
    let recovered = file.documents[1].as_object().unwrap();
    assert_eq!(recovered.anchor, 2);
    assert_eq!(fields(recovered).str(&["m_Name"]), Some("recovered"));
    assert!(file.has_errors);
}

#[test]
fn empty_and_malformed_class_mappings_are_tolerant_error_records() {
    for body in ["", "{}", "[]", "GameObject: null"] {
        let text = format!("--- !u!1 &1\n{body}\n--- !u!1 &2\nGameObject:\n  m_Name: recovered\n");
        let file = parse_str(&text, "t.unity").unwrap();
        assert_eq!(file.documents.len(), 2, "body={body:?}");
        assert!(file.documents[0].is_error(), "body={body:?}");
        assert_eq!(file.documents[1].as_object().unwrap().anchor, 2);
    }
}

#[test]
fn unity_asset_types_and_importer_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    for (ext, id, class, field) in [
        ("prefab", 1, "GameObject", "m_IsActive"),
        ("unity", 4, "Transform", "m_LocalPosition"),
        ("asset", 114, "MonoBehaviour", "customField"),
        ("mat", 21, "Material", "m_SavedProperties"),
        ("physicMaterial", 134, "PhysicMaterial", "dynamicFriction"),
        ("flare", 121, "Flare", "m_Elements"),
    ] {
        let path = tmp.path().join(format!("example.{ext}"));
        std::fs::write(&path, format!("--- !u!{id} &10\n{class}:\n  {field}: 1\n")).unwrap();
        let file = parse_file(&path).unwrap();
        let doc = file.documents[0].as_object().unwrap();
        assert_eq!(doc.object_name, class, "extension {ext}");
        assert_eq!(doc.anchor, 10);
        assert!(fields(doc).child(field).is_some(), "field {field} in {ext}");
    }
    // Sidecar .meta is merged into the asset parse.
    let meta = tmp.path().join("example.mat.meta");
    std::fs::write(
        &meta,
        "fileFormatVersion: 2\nguid: 12345678901234567890123456789012\nNativeFormatImporter:\n  mainObjectFileID: 2100000\n",
    )
    .unwrap();
    let file = parse_file(tmp.path().join("example.mat")).unwrap();
    assert_eq!(file.meta_info.guid, "12345678901234567890123456789012");
    assert_eq!(file.meta_info.importer, "NativeFormatImporter");
}

#[test]
fn leaf_scalars_parse_unity_numeric_spellings() {
    let text = "--- !u!21 &2100000\nMaterial:\n  m_Floats:\n    _Gain: 0.1\n    _Hex: 0x3f800000\n";
    let file = parse_str(text, "t.mat").unwrap();
    let doc = file.documents[0].as_object().unwrap();
    let floats = fields(doc).get(&["m_Floats"]).unwrap();
    assert_eq!(
        floats.child("_Gain").and_then(|n| n.value.as_f64()),
        Some(0.1)
    );
    // Unity hex float bits (0x3f800000 = 1.0f) decode to the raw integer.
    assert_eq!(
        floats.child("_Hex").and_then(|n| n.value.as_i64()),
        Some(0x3f800000)
    );
}
