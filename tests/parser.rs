use serde::Deserialize;
use serde_json::json;
use unity_parse::{Reference, parse_file, parse_str};

#[test]
fn unity_ids_stripped_components_and_pointers() {
    let text = "\u{feff}%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!1 &9007199254740993\nGameObject:\n  m_Name: 0003\n  m_Component:\n  - component: {fileID: -42}\n--- !u!114 &-42 stripped\nMonoBehaviour:\n  m_GameObject: {fileID: 9007199254740993}\n  m_Nothing: {fileID: 0}\n  a/b~c: {fileID: -1, guid: 00000000000000000000000000000009, type: 3}\n  note: |-\n    --- !u!4 &5\n    Привет";
    let docs = parse_str(&text.replace('\n', "\r\n")).unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].file_id.as_deref(), Some("9007199254740993"));
    assert_eq!(docs[0].name(), Some("0003"));
    assert_eq!(docs[0].references()[0].field, "/m_Component/0/component");
    let d = &docs[1];
    assert_eq!((d.line, d.class_id, d.stripped), (8, Some(114), true));
    assert_eq!(d.data["note"], "--- !u!4 &5\nПривет");
    let refs = d.references();
    assert_eq!(refs.len(), 2);
    assert!(refs.contains(&Reference { field: "/a~1b~0c".into(), file_id: "-1".into(),
        guid: Some("00000000000000000000000000000009".into()), type_id: Some(3) }));
    for r in refs { assert_eq!(d.data.pointer(&r.field).unwrap()["fileID"], r.file_id); }
}

#[test]
fn asset_import_into_rust_and_hex_round_trip() {
    #[derive(Deserialize)]
    struct Image { #[serde(rename="m_Width")] width: usize, #[serde(rename="m_Bias")] bias: f64 }
    let bytes = "00ff0180".repeat(1024);
    let text = format!("--- !u!28 &28\nTexture2D:\n  m_Width: 32\n  m_Bias: -2e-3\n  _typelessdata: {bytes}\n  m_IndexBuffer: 00000100\n  m_Extra: {{a: '123', b: .inf, c: 0x3f800000, d: 001}}\n  m_Empty:\n");
    let doc = parse_str(&text).unwrap().remove(0);
    let image: Image = doc.decode().unwrap();
    assert_eq!((image.width, image.bias), (32, -0.002));
    assert_eq!(doc.bytes("/_typelessdata").unwrap(), [0,255,1,128].repeat(1024));
    assert_eq!(doc.bytes("/m_IndexBuffer").unwrap(), [0,0,1,0]);
    assert_eq!(doc.data["m_Extra"], json!({"a":"123", "b":".inf", "c":"0x3f800000", "d":"001"}));
    assert_eq!(doc.data["m_Empty"], "");
}

#[test]
fn malformed_input_does_not_produce_partial_objects() {
    for text in ["", "\0foo", "guid: bad", "--- !u!1 &1\nGameObject:\n  a: 1\n  a: 2",
        "--- !u!1 &1\nGameObject: {}\n--- !u!4 &1\nTransform: {}", "--- !u!2 &xx\nCamera: {}",
        "--- !u!1 &1\nGameObject: {}\n--- !u!4 &4\nTransform: ["] {
        assert!(parse_str(text).is_err(), "accepted {text}");
    }
}

#[test]
fn unity_asset_types_and_importer_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    for (ext, id, class, field, value) in [
        ("prefab",1,"GameObject","m_IsActive","1"), ("unity",4,"Transform","m_LocalPosition","{x: -1, y: 0, z: 2}"),
        ("asset",114,"MonoBehaviour","customField","[1, 2, 3]"), ("RENDERTEXTURE",84,"RenderTexture","m_DepthFormat","2"),
        ("anim",74,"AnimationClip","m_RotationCurves","[{curve: {m_Curve: [{time: 0, value: 4}]}}]"),
        ("texture2D",28,"Texture2D","m_MipCount","11"), ("mat",21,"Material","m_SavedProperties","{m_Floats: [{_Gain: 0.1}]}"),
        ("physicMaterial",134,"PhysicMaterial","dynamicFriction","0.25"),
        ("overrideController",221,"AnimatorOverrideController","m_Clips","[{m_OverrideClip: {fileID: 9}}]"),
        ("flare",121,"Flare","m_Elements","[{m_Color: {r: 1, g: 1, b: 1, a: 1}}]"),
    ] {
        let path = tmp.path().join(format!("example.{ext}"));
        std::fs::write(&path, format!("--- !u!{id} &10\n{class}:\n  {field}: {value}\n")).unwrap();
        let d = parse_file(&path).unwrap().remove(0);
        assert_eq!((d.class.as_str(),d.class_id), (class,Some(id)));
        assert!(!d.data[field].is_string() && !d.data[field].is_null());
    }
    let meta = tmp.path().join("example.mat.meta");
    std::fs::write(&meta, "fileFormatVersion: 2\nguid: 12345678901234567890123456789012\nNativeFormatImporter:\n  mainObjectFileID: 2100000\n").unwrap();
    let d = parse_file(meta).unwrap().remove(0);
    assert_eq!(d.guid(), Some("12345678901234567890123456789012"));
    assert_eq!(d.data["NativeFormatImporter"]["mainObjectFileID"], "2100000");
}

/// Optional differential check against an arbitrary local Unity text project.
#[test]
#[ignore = "set UNITY_ASSETS to an Assets directory"]
#[cfg(feature="cli")]
fn compare_project_headers_and_buffers() {
    let root = std::env::var_os("UNITY_ASSETS").unwrap();
    let (mut files, mut objects, mut failed) = (0, 0, 0);
    for entry in walkdir::WalkDir::new(root) {
        let entry = entry.unwrap();
        let path = entry.path();
        let Some(ext) = unity_parse::extension(path) else { continue };
        if !entry.file_type().is_file() { continue; }
        files += 1;
        let docs = match parse_file(path) {
            Ok(d) => d,
            Err(e) => { if failed < 15 { eprintln!("{}: {e:#}", path.display()); } failed += 1; continue; }
        };
        if ext == "meta" { assert!(docs[0].guid().is_some()); continue; }
        objects += docs.len();
        let source = std::fs::read_to_string(path).unwrap();
        let mut headers = source.lines().filter(|l| l.starts_with("--- !u!"));
        for d in docs {
            let header = headers.next().unwrap();
            assert!(header.starts_with(&format!("--- !u!{} &{}", d.class_id.unwrap(), d.file_id.as_ref().unwrap())));
            if let Some(size) = d.data["image data"].as_u64() && size > 0 {
                assert_eq!(d.bytes("/_typelessdata").unwrap().len() as u64, size, "{}", path.display());
            }
        }
        assert!(headers.next().is_none());
    }
    eprintln!("{files} files, {objects} objects, {failed} errors");
    assert!(files > 0 && objects > 0 && failed == 0);
}
