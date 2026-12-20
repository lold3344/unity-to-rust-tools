# AGENTS.md — unity-to-rust-tools

Guidance for AI agents working in this repository.

## What this is

`unity-parse`: a Rust library + CLI that reads Unity project asset files and
turns them into JSON for programmatic consumers (AI agents, importers,
migration tools).

## Commands

```sh
cargo test                    # 13 tests, must stay green
cargo build --bins            # lib + unity-parse CLI
cargo run --bin unity-parse -- parse <file.prefab>   # smoke test
```

## Hard rules

1. **Tolerant parsing is the product.** A partially corrupt Unity YAML file
   must yield error *records* in `documents`, not abort the whole parse.
   Never introduce a path where one bad document kills the file. Malformed
   *structure* (bad header) → `Document::Error`; the rest keeps going.
2. **Don't lose Unity's spellings.** Hex float bits (`0x3f800000`), `.inf`,
   inline hex blobs, and `--- !u!` anchors/class-ids are semantic. Decode
   them, but never silently.
3. **Document order matters.** `UnityNode.children` preserve source order;
   consumers (diffing, migration) rely on it. Don't sort.
4. **`Document` is untagged serde** (`Object` vs `ParseError`). Keep both
   variants' fields disjoint enough that untagged deserialization stays
   unambiguous.

## Data model (read before editing)

```
FileData
 └─ documents: Vec<Document>
      ├─ Object { object_name, anchor, line, data: UnityNode }
      └─ ParseError { error, anchor, line }
```

An `Object`'s `data` is a `UnityNode` whose **single root child** is named
after the class (`GameObject`, `Material`, ...); that child's children are
the object fields. Use `data.get(&["m_Name"])` / `.child(...)` /
`.str(...)`, `PPtr::from_node` for `{fileID, guid, type}` refs.

## Known state

- The lib (`src/lib.rs`, modules, `tests/parser.rs`) builds and tests clean.
- `src/main.rs` (the `unity-parse` CLI) is wired to the real API; index
  subcommands (`stats`/`find`/`resolve`/`errors`) query the SQLite index
  built by `unity-parse index`.
- `src/bin/unity_parse.rs` is an older alternative CLI kept for reference.
- Remaining warnings: a few dead-code fields in `parse.rs`/`values.rs`.
- `scripts/export_ksp_menu.py` and `scripts/export_ksp_loading.py` are
  read-only KSP recovery tools. Their generated JSON/PNG outputs belong outside
  both the game installation and repository; never commit recovered game data.
- `python -m unittest discover -s tests -v` runs the standard-library menu
  exporter tests. The symlink-overlap test may skip when Windows disallows
  creating directory symlinks.

## Conventions

- Errors: `error::Error` enum; I/O and DB errors carry path/notes.
- JSON output from the CLI is NDJSON (one object per line) via `serde_json`.
- Dependencies: keep the core parser lean; SQLite (`rusqlite`) and `walkdir`
  are already in use.
