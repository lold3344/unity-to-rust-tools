# unity-parse

`unity-parse` is a Rust library and command-line tool for turning supported Unity project files into machine-readable data. It reads Unity text/YAML assets and emits JSON for tools, importers, migration workflows, and AI agents.

The parser supports Unity asset types including `.prefab`, `.asset`, `.meta`, `.unity`, `.anim`, `.texture2D`, and `.mat`. It preserves document order and Unity-specific values, and can keep parse errors for malformed documents without discarding the rest of a file. Additional features include compact object views, subtree extraction, and GUID/reference indexes.

This is a parser and asset-inspection toolkit, not a Unity runtime or a general-purpose reader for every binary asset bundle. File extensions alone do not guarantee that an arbitrary asset is supported.

The repository also contains read-only recovery exporters for selected Kerbal Space Program menu and loading data. They operate on a user's own local game installation; recovered game data and exported JSON/PNG files are not included in this repository and should remain outside it.

The project is released under the MIT License; see [LICENSE](LICENSE).
