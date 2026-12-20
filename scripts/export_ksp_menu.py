"""Recover KSP's level2 menu, legacy TMP font, and locale fallbacks from read-only data.

Dependencies (the versions used to validate the original export):
    python -m pip install UnityPy==1.25.4 TypeTreeGeneratorAPI==0.0.10

Usage:
    python scripts/export_ksp_menu.py --game-root <KSP-install> --output <directory>

The output directory must be outside the game installation and this repository.
It receives ksp_mainmenu_recovered.json (schemaVersion=1), the sibling
JD-LCD_rounded_SDF_Atlas.png, ordered fallbackFonts with sibling PNGs,
generated schemas, and validation/provenance JSON.
Never commit these proprietary outputs, game assemblies, or extracted assets.
No game code is executed and no source assets are saved or modified. Managed
schemas are generated with AssetsTools; UnityPy supplies the version-specific
MonoBehaviour header. Every recovered managed object must consume its complete
payload and re-encode byte-identically before any output files are published.

This targets the validated KSP layout: level2 MainMenuEnvLogic 2349 and
TextMeshPro 2295..2315. Font, material, atlas, and camera references are resolved
from the actual serialized fields, not inferred from object names or positions.
"""

import argparse
import hashlib
import importlib.metadata
import json
import re
import sys
import tempfile
from pathlib import Path

SCHEMA_VERSION = 1
JSON_NAME = "ksp_mainmenu_recovered.json"
ATLAS_NAME = "JD-LCD_rounded_SDF_Atlas.png"
BASE_VALIDATED_COUNT = 24  # MainMenuEnvLogic + 21 labels + primary font + FontLoader
NODE_FIELDS = ("m_Level", "m_Type", "m_Name", "m_ByteSize", "m_Version", "m_MetaFlag")
# KSP's shipped English UI strings paired with the same tokens in dictionary.cfg.
# The installation dictionary contains only its selected locale (Russian here).
ENGLISH_UI = {
    "#autoLOC_6002489": "ESA Missions", "#autoLOC_1900240": "New Game",
    "#autoLOC_6002490": "New ESA Missions!",
    "#autoLOC_1900241": "Continue Game", "#autoLOC_1900242": "Add-ons",
    "#autoLOC_1900244": "Community", "#autoLOC_1900247": "Start Game",
    "#autoLOC_1900249": "Credits", "#autoLOC_8003300": "About Breaking Ground...",
    "#autoLOC_1900251": "Settings", "#autoLOC_1900252": "Quit",
    "#autoLOC_8200060": "Mission Builder", "#autoLOC_8001030": "About Making History...",
    "#autoLOC_8200059": "Play Missions", "#autoLOC_1900254": "Scenarios",
    "#autoLOC_1900255": "Back", "#autoLOC_8003366": "KSP Merchandise",
    "#autoLOC_1900256": "Training", "#autoLOC_8200013": "New",
}


class ExportError(ValueError):
    """The source layout or validation does not support a trustworthy export."""


def paths_overlap(first, second):
    first, second = Path(first).resolve(), Path(second).resolve()
    return first.is_relative_to(second) or second.is_relative_to(first)


def validate_paths(game_root, output):
    root, output = Path(game_root).expanduser().resolve(), Path(output).expanduser().resolve()
    if paths_overlap(root, output):
        raise ExportError("Game root and output must not overlap in either direction")
    repository = Path(__file__).resolve().parents[1]
    if paths_overlap(repository, output):
        raise ExportError("Output must not overlap the exporter repository")
    data = root / "KSP_x64_Data"
    for relative in ("level0", "level2", "globalgamemanagers", "Managed/Assembly-CSharp.dll"):
        path = data / relative
        if not path.is_file() or not path.resolve().is_relative_to(root):
            raise ExportError(f"Missing source file or source symlink outside game root: {path}")
    dictionary = root / "GameData/Squad/Localization/dictionary.cfg"
    if not dictionary.is_file() or not dictionary.resolve().is_relative_to(root):
        raise ExportError(f"Missing source localization or external symlink: {dictionary}")
    if output.exists() and not output.is_dir():
        raise ExportError(f"Output is not a directory: {output}")
    return root, output


def clone_node(node, node_factory):
    result = node_factory(
        node.m_Level, node.m_Type, node.m_Name, node.m_ByteSize, node.m_Version,
        m_MetaFlag=node.m_MetaFlag,
    )
    result.m_Children = [clone_node(child, node_factory) for child in node.m_Children]
    return result


def convert_schema(generated, canonical_header, node_factory):
    names = [child.m_Name for child in canonical_header.m_Children]
    if [child.m_Name for child in generated.m_Children[:len(names)]] != names:
        raise ExportError("Generated schema does not start with the expected MonoBehaviour header")
    result = clone_node(generated, node_factory)
    # Generator 0.0.10 aligns m_Script instead of m_Enabled. Use the canonical
    # header for this Unity version rather than correcting hard-coded offsets.
    result.m_Children = [clone_node(c, node_factory) for c in canonical_header.m_Children] + result.m_Children[len(names):]
    return result


def roundtrip_record(raw, encoded, *, file, path_id, fullname):
    record = {
        "file": file, "pathID": path_id, "class": fullname,
        "byteSize": len(raw), "encodedByteSize": len(encoded),
        "readConsumedEntireObject": True, "roundTripByteIdentical": encoded == raw,
        "sha256": hashlib.sha256(raw).hexdigest(),
    }
    if raw != encoded:
        record["differentByteCount"] = sum(a != b for a, b in zip(raw, encoded)) + abs(len(raw) - len(encoded))
    return record


def validate_roundtrips(records, expected_count=BASE_VALIDATED_COUNT):
    if len(records) != expected_count:
        raise ExportError(f"Expected {expected_count} validated objects, got {len(records)}")
    identities = {(r["file"], r["pathID"]) for r in records}
    if len(identities) != len(records):
        raise ExportError("Duplicate object in round-trip validation")
    for record in records:
        if (record.get("readConsumedEntireObject") is not True
                or record.get("roundTripByteIdentical") is not True
                or record.get("byteSize") != record.get("encodedByteSize")):
            raise ExportError(f"Round-trip validation failed: {record['file']} pathID {record['pathID']}")


def parse_localization(text):
    match = re.search(r"^\s*([\w-]+)\s*\r?\n\s*\{", text[text.find("{") + 1:], re.M)
    translations = {}
    for line_no, line in enumerate(text.splitlines(), 1):
        entry = re.match(r"^\s*(#autoLOC_\d+)\s*=\s?(.*)$", line)
        if entry:
            translations[entry.group(1)] = {"value": entry.group(2).strip(), "sourceLine": line_no}
    return match.group(1) if match else None, translations


def parse_build_locale(text):
    # Localizer.GetLanguageIdFromFile defaults to en-us and keeps the last match.
    locale = "en-us"
    for line in text.splitlines():
        parts = line.split("=")
        if "language" in line and len(parts) == 2:
            locale = parts[1].strip()
    return locale


def select_menu_fallbacks(menu_settings, locale, serialized_fallbacks):
    # FontSettings searches backwards, then replaces the primary font's list in
    # the selected row's order. Without a match it leaves that list untouched.
    for settings in reversed(menu_settings["LanguageSettings"]):
        if settings["langCode"] == locale:
            return settings["FallbackFonts"], True
    return serialized_fallbacks, False


def source_file(data, relative):
    path = (data / relative).resolve()
    if not path.is_relative_to(data.resolve()) or not path.is_file():
        raise ExportError(f"Asset reference outside data directory or missing: {relative}")
    return path


def pointer_file(assets_file, pointer):
    file_id = pointer["m_FileID"]
    if file_id == 0:
        return assets_file.name
    if not 1 <= file_id <= len(assets_file.externals):
        raise ExportError(f"Invalid external file ID: {file_id}")
    return assets_file.externals[file_id - 1].path


def local_path_id(pointer):
    if pointer["m_FileID"] != 0:
        raise ExportError(f"Expected scene-local reference, got {pointer}")
    return pointer["m_PathID"]


def collect_export(root):
    try:
        import UnityPy
        from UnityPy.helpers.Tpk import get_typetree_node
        from UnityPy.helpers.TypeTreeGenerator import TypeTreeGenerator
        from UnityPy.helpers.TypeTreeHelper import write_typetree
        from UnityPy.helpers.TypeTreeNode import TypeTreeNode
        from UnityPy.streams.EndianBinaryWriter import EndianBinaryWriter
        import TypeTreeGeneratorAPI  # noqa: F401; fail early if the optional backend is absent
    except ImportError as error:
        raise ExportError("Install UnityPy==1.25.4 and TypeTreeGeneratorAPI==0.0.10; see module docstring") from error

    data = root / "KSP_x64_Data"
    environments = {}

    def load_file(name):
        if name not in environments:
            environments[name] = UnityPy.load(str(source_file(data, name)))
        return next(iter(environments[name].files.values()))

    scene_file = load_file("level2")
    version = scene_file.unity_version
    generator = TypeTreeGenerator(version, generator="AssetsTools")
    assemblies = []
    for path in sorted((data / "Managed").glob("*.dll")):
        path = source_file(data, path.relative_to(data))
        raw = path.read_bytes()
        generator.load_dll(raw)
        assemblies.append({"name": path.name, "sha256": hashlib.sha256(raw).hexdigest()})
    schemas, validation = {}, []

    def decode_managed(obj, expected_class):
        head = obj.parse_monobehaviour_head()
        script = head.m_Script.deref_parse_as_object()
        fullname = (script.m_Namespace + "." if script.m_Namespace else "") + script.m_ClassName
        if fullname != expected_class:
            raise ExportError(f"Unexpected class at {obj.path_id}: {fullname}, expected {expected_class}")
        key = (script.m_AssemblyName, fullname)
        if key not in schemas:
            schemas[key] = convert_schema(
                generator.get_nodes_up(*key), get_typetree_node(114, obj.version), TypeTreeNode,
            )
        node = schemas[key]
        raw = obj.get_raw_data()
        parsed = obj.read_typetree(nodes=node, check_read=True)
        if parsed["m_Script"] != {"m_FileID": head.m_Script.m_FileID, "m_PathID": head.m_Script.m_PathID}:
            raise ExportError(f"Script reference changed while decoding {obj.path_id}")
        writer = EndianBinaryWriter(endian=obj.reader.endian)
        write_typetree(parsed, node, writer, obj.assets_file)
        validation.append(roundtrip_record(raw, writer.bytes, file=obj.assets_file.name, path_id=obj.path_id, fullname=fullname))
        return {"pathID": obj.path_id, "class": fullname, "data": parsed}

    menu = decode_managed(scene_file.objects[2349], "MainMenuEnvLogic")
    texts = [decode_managed(scene_file.objects[pid], "TMPro.TextMeshPro") for pid in range(2295, 2316)]
    font_pointer = texts[0]["data"]["m_fontAsset"]
    if any(text["data"]["m_fontAsset"] != font_pointer for text in texts):
        raise ExportError("Menu texts refer to different font assets")
    def identity(owner, pointer):
        return pointer_file(owner, pointer), pointer["m_PathID"]

    def resolve(owner, pointer):
        name, pid = identity(owner, pointer)
        return load_file(name).objects[pid]

    atlases = {}

    def export_font(owner, pointer, atlas_file):
        obj = resolve(owner, pointer)
        asset = decode_managed(obj, "TMPro.TMP_FontAsset")
        asset["assetFile"] = obj.assets_file.name
        support = []
        for role, kind in (("material", "Material"), ("atlas", "Texture2D")):
            item = resolve(obj.assets_file, asset["data"][role])
            if item.type.name != kind:
                raise ExportError(f"Font {obj.path_id} {role} did not resolve to a {kind}")
            parsed = item.read_typetree()
            if role == "atlas":
                parsed.pop("image data", None)
                parsed.pop("m_ImageData", None)
                atlases[atlas_file] = item.read().image
            support.append({"role": role, "pathID": item.path_id, "type": kind,
                            "assetFile": item.assets_file.name, "data": parsed})
        return asset, support

    font, font_support = export_font(scene_file, font_pointer, ATLAS_NAME)
    font_name = font["assetFile"]
    if font["data"]["m_Name"] != "JD-LCD_rounded SDF":
        raise ExportError(f"Unexpected font asset: {font['data']['m_Name']}")

    dictionary = root / "GameData/Squad/Localization/dictionary.cfg"
    dictionary_locale, translations = parse_localization(dictionary.read_text(encoding="utf-8-sig"))
    build_id = root / "buildID64.txt"
    if not build_id.resolve().is_relative_to(root):
        raise ExportError(f"Build ID points outside game root: {build_id}")
    locale = parse_build_locale(build_id.read_text(encoding="utf-8-sig") if build_id.exists() else "")
    if dictionary_locale != locale:
        raise ExportError(f"Stock build locale {locale!r} does not match dictionary locale {dictionary_locale!r}")

    loading_file = load_file("level0")
    loader = decode_managed(loading_file.objects[191], "FontLoader")
    loader["assetFile"] = loading_file.name
    menu_settings = loader["data"]["MenuFontSettings"]
    if loader["data"]["m_Enabled"] != 1 or identity(loading_file, menu_settings["Font"]) != identity(scene_file, font_pointer):
        raise ExportError("Startup FontLoader is disabled or targets a different menu font")
    pointers, matched_language = select_menu_fallbacks(menu_settings, locale, font["data"]["fallbackFontAssets"])
    owner = loading_file if matched_language else load_file(font_name)
    fallback_fonts = []
    for index, pointer in enumerate(pointers, 1):
        atlas_file = f"menu_fallback_{index:02d}_{pointer['m_PathID']}_Atlas.png"
        asset, support = export_font(owner, pointer, atlas_file)
        fallback_fonts.append({"fontAsset": asset, "fontSupport": support, "atlasFile": atlas_file})
    validate_roundtrips(validation, BASE_VALIDATED_COUNT + len(fallback_fonts))
    builtins = {}

    def builtin(pid):
        if not pid:
            return None
        if pid not in builtins:
            obj = scene_file.objects[pid]
            builtins[pid] = {"pathID": pid, "type": obj.type.name, "data": obj.read_typetree()}
        return builtins[pid]

    def game_object(pid):
        seen = set()
        while pid:
            if pid in seen:
                raise ExportError(f"Cyclic GameObject reference at {pid}")
            seen.add(pid)
            item = builtin(pid)
            if item["type"] == "GameObject":
                return item
            pid = local_path_id(item["data"].get("m_GameObject", {"m_FileID": 0, "m_PathID": 0}))
        return None

    def object_name(pid):
        go = game_object(pid)
        return go["data"]["m_Name"] if go else None

    labels = []
    for text in texts:
        d = text["data"]
        go = game_object(local_path_id(d["m_GameObject"]))
        layout = []
        for component in go["data"]["m_Component"]:
            pid = local_path_id(component["component"])
            obj = scene_file.objects.get(pid)
            if obj and obj.type.name in ("RectTransform", "Transform", "BoxCollider", "MeshRenderer"):
                layout.append(builtin(pid))
        labels.append({
            "componentPathID": text["pathID"], "gameObjectPathID": go["pathID"],
            "gameObjectName": go["data"]["m_Name"], "serializedText": d["m_text"],
            "installedLocalization": translations.get(d["m_text"]),
            "englishLocalization": ENGLISH_UI.get(d["m_text"]),
            "fontReference": d["m_fontAsset"],
            "fontReferenceResolved": {"file": font_name, "pathID": font["pathID"]},
            "sharedMaterialReference": d["m_sharedMaterial"], "fontSize": d["m_fontSize"],
            "fontColor": d["m_fontColor"], "textAlignment": d["m_textAlignment"],
            "layoutAndRenderer": layout,
        })

    m = menu["data"]
    camera_pid = local_path_id(m["landscapeCamera"])
    camera, camera_go = builtin(camera_pid), game_object(camera_pid)
    if camera["type"] != "Camera":
        raise ExportError("landscapeCamera does not reference a Camera")
    for component in camera_go["data"]["m_Component"]:
        pid = local_path_id(component["component"])
        if scene_file.objects[pid].type.name in ("Transform", "RectTransform"):
            builtin(pid)
    stages = []
    for i, stage in enumerate(m["camPivots"]):
        entry = {"stage": i}
        for role, pointer in stage.items():
            pid = local_path_id(pointer)
            entry[role] = {"reference": pointer, "gameObjectName": object_name(pid), "transform": builtin(pid)}
        stages.append(entry)
    areas = [{"reference": ptr, "gameObject": game_object(local_path_id(ptr))} for ptr in m["areas"]]

    font_support, atlas = [], None
    for role in ("material", "atlas"):
        pid = local_path_id(font["data"][role])
        obj = font_file.objects[pid]
        parsed = obj.read_typetree()
        if obj.type.name == "Texture2D":
            parsed.pop("image data", None)
            parsed.pop("m_ImageData", None)
            atlas = obj.read().image
        font_support.append({"role": role, "pathID": obj.path_id, "type": obj.type.name, "data": parsed})
    if atlas is None:
        raise ExportError("Font atlas did not resolve to a Texture2D")

    resource_env = UnityPy.load(str(source_file(data, "globalgamemanagers")))
    resource_entries = []
    for obj in resource_env.objects:
        if obj.type.name == "ResourceManager":
            for name, ptr in obj.read_typetree().get("m_Container", []):
                if "jd-lcd" in name.lower():
                    resource_entries.append({"resourcePath": name, "reference": ptr, "serializedFile": obj.assets_file.name, "externalFilePath": pointer_file(obj.assets_file, ptr)})

    for entry in list(builtins.values()):
        if entry["type"] not in ("Transform", "RectTransform"):
            continue
        father = local_path_id(entry["data"].get("m_Father", {"m_FileID": 0, "m_PathID": 0}))
        seen = set()
        while father:
            if father in seen:
                raise ExportError(f"Cyclic transform hierarchy at {father}")
            seen.add(father)
            parent = builtin(father)
            game_object(father)
            father = local_path_id(parent["data"].get("m_Father", {"m_FileID": 0, "m_PathID": 0}))

    result = {
        "schemaVersion": SCHEMA_VERSION,
        "metadata": {
            "gameRoot": str(root), "unityVersion": version, "UnityPyVersion": UnityPy.__version__,
            "TypeTreeGeneratorAPIVersion": importlib.metadata.version("TypeTreeGeneratorAPI"),
            "generatorBackend": "AssetsTools", "localizationFile": str(dictionary), "installedLocale": locale,
            "sceneExternals": [{"fileID": i + 1, "path": x.path} for i, x in enumerate(scene_file.externals)],
            "resourcesFontEntries": resource_entries,
            "note": "Full schemas generated from the installed managed DLLs; MonoBehaviour header replaced by UnityPy version-specific built-in schema to correct generator alignment. No original/export files changed.",
        },
        "mainMenuEnvLogic": menu, "textComponents": texts, "labels": labels,
        "camera": camera, "cameraGameObject": camera_go, "cameraStages": stages, "areas": areas,
        "startingAreaName": object_name(local_path_id(m["startingArea"])),
        "fontAsset": font, "fontSupport": font_support, "validation": validation,
    }
    sidecars = {
        "validation.json": validation, "managed_assembly_manifest.json": assemblies,
        "scene_builtin_references.json": list(builtins.values()),
    }
    schema_text = {}
    for (_, fullname), node in schemas.items():
        stem = "schema_" + fullname.replace(".", "_")
        sidecars[stem + ".json"] = [{key: getattr(n, key) for key in NODE_FIELDS} for n in node.traverse()]
        schema_text[stem + ".txt"] = node.dump_structure()
    return result, atlas, sidecars, schema_text


def publish_export(output, result, atlas, sidecars, schema_text):
    validate_roundtrips(result["validation"])
    if result.get("schemaVersion") != SCHEMA_VERSION:
        raise ExportError("Unsupported output schema version")
    serialized = {name: json.dumps(value, ensure_ascii=False, indent=2) for name, value in sidecars.items()}
    serialized[JSON_NAME] = json.dumps(result, ensure_ascii=False, indent=2)
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".ksp-export-", dir=output) as temporary:
        stage = Path(temporary)
        for name, text in {**serialized, **schema_text}.items():
            (stage / name).write_text(text, encoding="utf-8")
        atlas.save(stage / ATLAS_NAME)
        for path in stage.iterdir():
            if path.name != JSON_NAME:
                path.replace(output / path.name)
        # The final JSON is the completion marker, published only after validation
        # and successful serialization of all outputs, including the sibling atlas.
        (stage / JSON_NAME).replace(output / JSON_NAME)
    return output / JSON_NAME


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--game-root", required=True, type=Path, help="Original KSP installation directory")
    parser.add_argument("--output", required=True, type=Path, help="Output directory outside the game and repository")
    args = parser.parse_args(argv)
    try:
        root, output = validate_paths(args.game_root, args.output)
        result, atlas, sidecars, schema_text = collect_export(root)
        final = publish_export(output, result, atlas, sidecars, schema_text)
    except (ExportError, OSError, KeyError, ValueError, AssertionError, RuntimeError) as error:
        print(f"Export failed: {error}", file=sys.stderr)
        return 1
    print(json.dumps({"output": str(final), "schemaVersion": SCHEMA_VERSION,
                      "objectsValidated": len(result["validation"]), "allRoundTripsByteIdentical": True,
                      "labels": len(result["labels"]), "glyphs": len(result["fontAsset"]["data"]["m_glyphInfoList"])}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
