"""Synthetic publication tests for the loading exporter; no game assets required."""

import importlib.util
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

SCRIPT = Path(__file__).resolve().parents[1] / "scripts/export_ksp_loading.py"
SPEC = importlib.util.spec_from_file_location("export_ksp_loading", SCRIPT)
exporter = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(exporter)


class LoadingPublicationTests(unittest.TestCase):
    def test_missing_object_reference_is_reported_with_context(self):
        with self.assertRaisesRegex(ValueError, r"Missing object reference level0:9"):
            exporter.lookup_object(SimpleNamespace(objects={}), 9, file_name="level0")

    def test_malformed_pointer_is_reported(self):
        with self.assertRaisesRegex(ValueError, r"Missing object reference level0:None"):
            exporter.lookup_object(SimpleNamespace(objects={}), None, file_name="level0")

    def result(self, count=1):
        records = [exporter.roundtrip_record(b"fixture", b"fixture", file="level0", path_id=i,
                                             fullname="Fixture") for i in range(count)]
        return {"schemaVersion": 1, "components": [{} for _ in records], "validation": records}

    def test_publishes_manifest_and_images_from_independent_fixture(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "export"
            image = SimpleNamespace(save=lambda path: path.write_bytes(b"synthetic png"))
            final = exporter.publish_loading(output, self.result(), {"loading_1.png": image})
            self.assertEqual((output / "loading_1.png").read_bytes(), b"synthetic png")
            self.assertEqual(final.name, "ksp_loading_recovered.json")
            self.assertIn('"schemaVersion": 1', final.read_text(encoding="utf-8"))

    def test_invalid_roundtrip_does_not_replace_previous_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            prior = output / "ksp_loading_recovered.json"
            prior.write_text("previous", encoding="utf-8")
            records = [exporter.roundtrip_record(b"expected", b"damaged", file="level0", path_id=1,
                                                  fullname="Fixture")]
            with self.assertRaises(exporter.ExportError):
                exporter.publish_loading(output, {"schemaVersion": 1, "components": [{}], "validation": records}, {})
            self.assertEqual(prior.read_text(encoding="utf-8"), "previous")

    def test_path_validation_rejects_output_inside_game_root(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "game"
            data = root / "KSP_x64_Data"
            for relative in ("level0", "Managed/Assembly-CSharp.dll"):
                path = data / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            with self.assertRaises(exporter.ExportError):
                exporter.validate_paths(root, root / "exports")


if __name__ == "__main__":
    unittest.main()
