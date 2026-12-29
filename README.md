# unity-parse

`unity-parse` is a Rust library and command-line tool for turning supported Unity project files into machine-readable data. It reads Unity text/YAML assets and emits JSON for tools, importers, migration workflows, and AI agents.

The parser supports Unity asset types including `.prefab`, `.asset`, `.meta`, `.unity`, `.anim`, `.texture2D`, and `.mat`. It preserves document order and Unity-specific values, and can keep parse errors for malformed documents without discarding the rest of a file. Additional features include compact object views, subtree extraction, and GUID/reference indexes.

This is a parser and asset-inspection toolkit, not a Unity runtime or a general-purpose reader for every binary asset bundle. File extensions alone do not guarantee that an arbitrary asset is supported.

The repository also contains read-only recovery exporters for selected Kerbal Space Program menu and loading data. They operate on a user's own local game installation; recovered game data and exported JSON/PNG files are not included in this repository and should remain outside it.

## Product boundary

`unity-parse` is an input/inspection stage, not an importer or runtime. Its JSON records serialized facts; it does not instantiate Unity objects, execute `MonoBehaviour` behavior, implement native components, or prove that dependencies resolve. Consumers should label parsed, resolved, lowered, rendered, and behaviorally implemented objects separately. A parse/index success must not be reported as implementation success.

Outputs are UTF-8 JSON Lines in the CLI. The Rust `Document` JSON representation is deliberately untagged: consumers distinguish objects (`objectName`, `anchor`, `line`, `data`) from parse errors (`error`, `anchor`, `line`). Array order is source order, including repeated keys. JSON shape changes require a crate-versioned compatibility review; SQLite `INDEX_DB_VERSION` is the independent index schema version. The current index is a lookup aid and does not certify pointer resolution or runtime readiness.

## Validation policy and limits

Validation is bounded, not an exhaustive Unity conformance proof. The parser defaults to a 256 MiB input cap; generated mutation tests cover a small fixed set of malformed headers, malformed YAML bodies, duplicate/empty structures and valid neighbors, not all YAML grammars, encodings, nesting depths, or adversarial resource patterns. Python exporter tests use synthetic fixtures and do not verify a real game installation. The `index` command rebuilds the database from the scanned tree by deleting the selected database before scanning. Per-file I/O and parse failures are reported, and the resulting index can be incomplete. SQLite schema version mismatches are rejected on open; no automatic migration is provided.

CLI commands emit JSON Lines on stdout for successful records. Failures are printed to stderr as JSON by the `unity-parse` binary's top-level error handler; this does not define a separate warning channel. The `errors` subcommand lists files whose indexed document count is zero; it does not list files with partial parse-error records. There is no evidence subcommand. The index is a lookup aid and does not establish reference resolution, lowering, rendering, or behavior implementation.

The project is released under the MIT License; see [LICENSE](LICENSE).
