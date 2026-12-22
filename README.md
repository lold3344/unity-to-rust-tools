# unity-parse

Reads Unity project assets (`.prefab`, `.asset`, `.meta`, `.unity`,
`.renderTexture`, `.anim`, `.texture2D`, `.mat`, `.physicMaterial`,
`.overrideController`, `.flare`) and emits JSON for programmatic consumers —
AI agents, importers, migration tools.

## Key properties

- **Tolerant of partially corrupt Unity YAML**: a document header error
  becomes an error record in the output; the remaining documents still parse.
- **Token-cheap views for LLM agents** (`compact` module): per-object
  name+type summaries and on-demand sub-tree extraction.
- **Incremental SQLite index** (`index_db`) of GUIDs and `fileID`
  references, queryable without file locks.
- **Fast text GUID index** (`meta_index`) with no SQLite dependency.
- Unity-specific scalars survive the round trip: hex float bits
  (`0x3f800000`), `.inf`, inline hex blobs (`_typelessdata`).

## Build

Install the current stable [Rust toolchain](https://rustup.rs/) and Git.
The repository is named `unity-to-rust-tools`; the library and primary CLI
are named `unity-parse`.

```sh
git clone https://github.com/lold3344/unity-to-rust-tools.git
cd unity-to-rust-tools
cargo build --release        # lib + `unity-parse` CLI
cargo test                   # 13 tests
python -m unittest discover -s tests -v  # KSP exporter tests (UnityPy not required)
```

The core parser reads supported Unity text/YAML assets; it is not a Unity
runtime or a C#-to-Rust transpiler. An extension alone does not guarantee that
an arbitrary binary asset or AssetBundle can be parsed by the YAML CLI.
The KSP recovery exporters below are separate tools with additional dependencies.

## KSP recovery exporters

`scripts/export_ksp_menu.py` recovers the main-menu scene data, TMP labels,
font atlas, and localization fallbacks. `scripts/export_ksp_loading.py`
recovers the loading scene's TMP/progress components and referenced splash
images. Both read an installed KSP copy without modifying it, validate managed
object round trips, and require the output directory to be outside both the
game installation and this repository. Install the pinned UnityPy and
TypeTreeGeneratorAPI versions listed in the exporter docstrings before use.
Recovered JSON and PNG files are external runtime inputs and must not be
committed.

```sh
python scripts/export_ksp_menu.py --game-root <KSP-install> --output <external-directory>
python scripts/export_ksp_loading.py --game-root <KSP-install> --output <external-directory>
```

## CLI

```
unity-parse parse <file> [--compact]     # one asset -> JSON
unity-parse parse-stdin [--name f.prefab] # YAML from stdin
unity-parse scan <dir>                   # list supported assets under a root
unity-parse index <dir> [--db out.db]    # build/refresh the SQLite GUID index
unity-parse guids <dir> [--prefix abc]   # query the GUID index
unity-parse schema                       # JSON schema of the parse output
unity-parse clip <file> <a.b.c>          # extract a sub-tree by dot path
```

All output is UTF-8 JSON.

## Library

```rust
use unity_parse::{parse_file, parse_str, Document};

let file = parse_file("Assets/Player.prefab")?;
for doc in &file.documents {
    if let Document::Object(obj) = doc {
        println!("{} anchor={}", obj.object_name, obj.anchor);
        // obj.data is a UnityNode tree; children are in document order:
        let name = obj.data.str(&["m_Name"]);
    }
}
```

Entry points: `parse_file` (asset + sidecar `.meta`), `parse_str` /
`parse_bytes`, `stream::load_document` / `stream_scripts` (typed access),
`index_db::parse_to_sqlite`, `meta_index::build_guids`.

### Data model

`FileData` → `Vec<Document>`, where each `Document` is either an `Object`
(one `--- !u!<class> &<anchor>` YAML doc) or a `ParseError` record. An
object body is a `UnityNode` tree whose single root child is the class name
(`GameObject:`, `Material:`, ...); that child's children are the fields.
`PPtr::from_node` decodes `{fileID, guid, type}` references.

## Layout

| File | Role |
|---|---|
| `src/parse.rs` | YAML → `FileData` (tolerant, policy-driven) |
| `src/model.rs` | `FileData`, `Document`, `Object`, `MetaInfo` |
| `src/values.rs` | `UnityNode` tree, `UnityValue`, `PPtr`, `Vector3` |
| `src/compact.rs` | Compact summaries / sub-tree clips for LLM consumers |
| `src/index_db.rs` | SQLite GUID/object/ref index |
| `src/meta_index.rs` | Text `guid → path` index |
| `src/class_names.rs` | Unity class-id ↔ name, extension classification |
| `src/guid.rs` | GUID extraction from `.meta` text |
| `src/yaml.rs` | YAML event plumbing |
| `src/main.rs` | `unity-parse` CLI |
| `tests/parser.rs` | Integration tests (tolerant parsing, scalars, sidecars) |

## Reporting issues and sharing data

Report bugs through [GitHub Issues](https://github.com/lold3344/unity-to-rust-tools/issues)
with the command, toolchain version, error, and a minimal input you are allowed
to share. Game installations, proprietary assets, and recovered JSON/PNG exports
are not distributed with this project and must not be included in issues or
pull requests. Use your own legally obtained data with the recovery exporters.

## License

MIT (see `LICENSE`).
