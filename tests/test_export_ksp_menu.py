"""Standard-library tests; no UnityPy, game assets, or native generator required."""

import importlib.util
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / "scripts/export_ksp_menu.py"
SPEC = importlib.util.spec_from_file_location("export_ksp_menu", SCRIPT)
exporter = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(exporter)


class Node:
    def __init__(self, level, kind, name, size, version, m_MetaFlag=0):
        self.m_Level, self.m_Type, self.m_Name = level, kind, name
        self.m_ByteSize, self.m_Version, self.m_MetaFlag = size, version, m_MetaFlag
        self.m_Children = []


def node(name, flag=0):
    return Node(1, "int", name, 4, 1, m_MetaFlag=flag)


class SchemaTests(unittest.TestCase):
    def test_converts_header_without_mutating_generated_schema(self):
        generated, canonical = node("Base"), node("Base")
        generated.m_Children = [node("m_Enabled"), node("m_Script", 16384), node("custom")]
        canonical.m_Children = [node("m_Enabled", 16384), node("m_Script")]
        converted = exporter.convert_schema(generated, canonical, Node)
        self.assertEqual([n.m_Name for n in converted.m_Children], ["m_Enabled", "m_Script", "custom"])
        self.assertEqual([n.m_MetaFlag for n in converted.m_Children], [16384, 0, 0])
        self.assertEqual(generated.m_Children[1].m_MetaFlag, 16384)
        self.assertIsNot(converted.m_Children[2], generated.m_Children[2])
        self.assertIsNot(converted.m_Children[0], canonical.m_Children[0])

    def test_rejects_unexpected_header(self):
        generated, canonical = node("Base"), node("Base")
        generated.m_Children, canonical.m_Children = [node("wrong")], [node("m_Enabled")]
        with self.assertRaises(exporter.ExportError):
            exporter.convert_schema(generated, canonical, Node)

    def test_localization_preserves_tokens_unicode_and_source_lines(self):
        locale, entries = exporter.parse_localization("Localization\n{\n ru\n {\n #autoLOC_1 = Начать игру\n }\n}")
        self.assertEqual(locale, "ru")
        self.assertEqual(entries["#autoLOC_1"], {"value": "Начать игру", "sourceLine": 5})

    def test_english_menu_translation_uses_stock_auto_loc_token(self):
        self.assertEqual(exporter.ENGLISH_UI["#autoLOC_1900247"], "Start Game")
        self.assertEqual(exporter.ENGLISH_UI["#autoLOC_1900251"], "Settings")

    def test_external_pointer_resolution(self):
        file = SimpleNamespace(name="level2", externals=[SimpleNamespace(path="sharedassets0.assets")])
        self.assertEqual(exporter.pointer_file(file, {"m_FileID": 1}), "sharedassets0.assets")
        self.assertEqual(exporter.pointer_file(file, {"m_FileID": 0}), "level2")
        for file_id in (-1, 2):
            with self.subTest(file_id=file_id), self.assertRaises(exporter.ExportError):
                exporter.pointer_file(file, {"m_FileID": file_id})
        with self.assertRaises(exporter.ExportError):
            exporter.local_path_id({"m_FileID": 1, "m_PathID": 42})


class ValidationTests(unittest.TestCase):
    def record(self, raw=b"abc", encoded=b"abc", path_id=1):
        return exporter.roundtrip_record(raw, encoded, file="level2", path_id=path_id, fullname="Example")

    def test_exact_roundtrip(self):
        record = self.record()
        exporter.validate_roundtrips([record], expected_count=1)
        self.assertEqual(record["byteSize"], 3)
        self.assertNotIn("differentByteCount", record)

    def test_mismatch_and_truncation(self):
        for raw, encoded in ((b"abc", b"axc"), (b"abc", b"ab"), (b"", b"x")):
            record = self.record(raw, encoded)
            self.assertEqual(record["differentByteCount"], 1)
            with self.assertRaises(exporter.ExportError):
                exporter.validate_roundtrips([record], expected_count=1)

    def test_empty_duplicate_and_incomplete_records(self):
        with self.assertRaises(exporter.ExportError):
            exporter.validate_roundtrips([])
        with self.assertRaises(exporter.ExportError):
            exporter.validate_roundtrips([self.record(), self.record()], expected_count=2)
        record = self.record()
        record["readConsumedEntireObject"] = False
        with self.assertRaises(exporter.ExportError):
            exporter.validate_roundtrips([record], expected_count=1)

    def test_failed_validation_never_publishes_or_creates_output(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "export"
            with self.assertRaises(exporter.ExportError):
                exporter.publish_export(output, {"schemaVersion": 1, "validation": []}, None, {}, {})
            self.assertFalse(output.exists())

    def test_failed_serialization_preserves_existing_final_json(self):
        records = [self.record(path_id=i) for i in range(exporter.BASE_VALIDATED_COUNT)]
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            final = output / exporter.JSON_NAME
            final.write_text("existing", encoding="utf-8")
            result = {"schemaVersion": 1, "validation": records, "notJson": object()}
            with self.assertRaises(TypeError):
                exporter.publish_export(output, result, None, {}, {})
            self.assertEqual(final.read_text(encoding="utf-8"), "existing")

    def test_publishes_versioned_json_and_sibling_atlas(self):
        records = [self.record(path_id=i) for i in range(exporter.BASE_VALIDATED_COUNT)]
        atlas = SimpleNamespace(save=lambda path: path.write_bytes(b"synthetic atlas"))
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "export"
            final = exporter.publish_export(output, {"schemaVersion": 1, "validation": records}, atlas, {}, {})
            self.assertTrue(final.is_file())
            self.assertEqual((output / exporter.ATLAS_NAME).read_bytes(), b"synthetic atlas")
            self.assertEqual(len(list(output.iterdir())), 2)


class PathTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.base = Path(self.temporary.name)
        self.root = self.base / "game"
        for relative in ("KSP_x64_Data/level0", "KSP_x64_Data/level2", "KSP_x64_Data/globalgamemanagers",
                         "KSP_x64_Data/Managed/Assembly-CSharp.dll", "GameData/Squad/Localization/dictionary.cfg"):
            path = self.root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()

    def test_accepts_disjoint_paths_and_does_not_create_output(self):
        output = self.base / "export"
        self.assertEqual(exporter.validate_paths(self.root, output), (self.root.resolve(), output.resolve()))
        self.assertFalse(output.exists())

    def test_rejects_game_overlap_in_both_directions(self):
        for output in (self.root, self.root / "export", self.base):
            with self.subTest(output=output), self.assertRaises(exporter.ExportError):
                exporter.validate_paths(self.root, output)

    def test_rejects_repository_output(self):
        with self.assertRaises(exporter.ExportError):
            exporter.validate_paths(self.root, SCRIPT.parent / "generated")

    def test_rejects_missing_source_and_output_file(self):
        output = self.base / "file"
        output.touch()
        with self.assertRaises(exporter.ExportError):
            exporter.validate_paths(self.root, output)
        with self.assertRaises(exporter.ExportError):
            exporter.validate_paths(self.base / "missing", self.base / "export")

    def test_source_reference_cannot_escape_data_directory(self):
        data = self.root / "KSP_x64_Data"
        with self.assertRaises(exporter.ExportError):
            exporter.source_file(data, "../GameData/Squad/Localization/dictionary.cfg")
        self.assertEqual(exporter.source_file(data, "level2"), (data / "level2").resolve())

    def test_resolved_symlink_overlap_is_rejected(self):
        link = self.base / "alias"
        try:
            link.symlink_to(self.root, target_is_directory=True)
        except OSError:
            self.skipTest("Directory symlink creation is unavailable")
        with self.assertRaises(exporter.ExportError):
            exporter.validate_paths(self.root, link / "export")

    def test_cli_requires_both_paths(self):
        with patch("sys.stderr"), self.assertRaises(SystemExit):
            exporter.main([])


if __name__ == "__main__":
    unittest.main()
