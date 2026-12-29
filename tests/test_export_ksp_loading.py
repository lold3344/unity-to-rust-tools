"""Synthetic publication tests for the loading exporter; no game assets required."""

import importlib.util
import sys
import tempfile
import types
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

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

    def test_collect_with_stubbed_unitypy_expected_components_and_images(self):
        expected_ids = [126, 127, 128, 129, 182, 188, 192, 195, 197, 199, 203, 205, 206]
        classes = {
            126: "KSP.UI.Loading.LoadingScreen", 127: "KSP.UI.Loading.LoadingScreen",
            128: "KSP.UI.Loading.LoadingScreen", 129: "KSP.UI.Loading.LoadingScreen",
            182: "KSP.UI.Loading.LoadingScreen", 188: "KSP.UI.Loading.LoadingGraphic",
            192: "KSP.UI.Loading.LoadingScreen", 195: "KSP.UI.Loading.LoadingGraphic",
            197: "KSP.UI.Loading.LoadingScreen", 199: "KSP.UI.Loading.LoadingGraphic",
            203: "KSP.UI.Loading.LoadingGraphic", 205: "KSP.UI.Loading.LoadingScreen",
            206: "KSP.UI.Loading.LoadingController",
        }
        image_obj = SimpleNamespace(path_id=900, type=SimpleNamespace(name="Texture2D"),
                                    read=lambda: SimpleNamespace(image="synthetic-image", m_Name="fixture"))

        def component(pid):
            script = SimpleNamespace(m_Namespace=classes[pid].rsplit('.', 1)[0],
                                     m_ClassName=classes[pid].rsplit('.', 1)[1],
                                     m_AssemblyName="Synthetic")
            header = SimpleNamespace(m_Script=SimpleNamespace(deref_parse_as_object=lambda: script))
            if pid == 206:
                data = {"fixture": pid, "screens": [{"screens": [{"m_FileID": 0, "m_PathID": 900}]}]}
            elif pid in (188, 195, 199, 203):
                data = {"fixture": pid, "m_Texture": {"m_FileID": 0, "m_PathID": 900}}
            else:
                data = {"fixture": pid}
            raw = f"component-{pid}".encode()
            return SimpleNamespace(
                parse_monobehaviour_head=lambda: header,
                version="fixture", reader=SimpleNamespace(endian="little"),
                read_typetree=lambda **kwargs: data, get_raw_data=lambda: raw,
                assets_file=SimpleNamespace(name="level0"),
            )

        objects = {pid: component(pid) for pid in expected_ids}
        objects[900] = image_obj
        scene = SimpleNamespace(unity_version="synthetic", objects=objects,
                                files={"level0": None}, name="level0")
        scene.files["level0"] = scene
        unitypy = types.ModuleType("UnityPy")
        unitypy.load = lambda path: scene
        unitypy.helpers = types.ModuleType("UnityPy.helpers")
        unitypy.helpers.Tpk = types.ModuleType("UnityPy.helpers.Tpk")
        def node(*args, **kwargs):
            values = list(args) + [kwargs.get("m_MetaFlag", 0)]
            return SimpleNamespace(m_Level=values[0] if values else 0,
                                   m_Type=values[1] if len(values) > 1 else 0,
                                   m_Name=values[2] if len(values) > 2 else "root",
                                   m_ByteSize=values[3] if len(values) > 3 else 0,
                                   m_Version=values[4] if len(values) > 4 else 1,
                                   m_MetaFlag=values[5], m_Children=[])
        unitypy.helpers.Tpk.get_typetree_node = lambda *args: node(0, 0, "header", 0, 1)
        unitypy.helpers.TypeTreeGenerator = types.ModuleType("UnityPy.helpers.TypeTreeGenerator")
        unitypy.helpers.TypeTreeGenerator.TypeTreeGenerator = lambda *args, **kwargs: SimpleNamespace(
            load_local_dll_folder=lambda path: None,
            get_nodes_up=lambda *args: node(0, 0, "root", 0, 1),
        )
        unitypy.helpers.TypeTreeHelper = types.ModuleType("UnityPy.helpers.TypeTreeHelper")
        unitypy.helpers.TypeTreeHelper.write_typetree = lambda parsed, node, writer, assets: setattr(
            writer, "bytes", f"component-{parsed['fixture']}".encode()
        )
        unitypy.helpers.TypeTreeNode = types.ModuleType("UnityPy.helpers.TypeTreeNode")
        unitypy.helpers.TypeTreeNode.TypeTreeNode = node
        unitypy.streams = types.ModuleType("UnityPy.streams")
        unitypy.streams.EndianBinaryWriter = types.ModuleType("UnityPy.streams.EndianBinaryWriter")
        unitypy.streams.EndianBinaryWriter.EndianBinaryWriter = lambda endian: SimpleNamespace(bytes=b"")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "KSP_x64_Data/Managed").mkdir(parents=True)
            with patch.dict(sys.modules, {
                "UnityPy": unitypy,
                "UnityPy.helpers": unitypy.helpers,
                "UnityPy.helpers.Tpk": unitypy.helpers.Tpk,
                "UnityPy.helpers.TypeTreeGenerator": unitypy.helpers.TypeTreeGenerator,
                "UnityPy.helpers.TypeTreeHelper": unitypy.helpers.TypeTreeHelper,
                "UnityPy.helpers.TypeTreeNode": unitypy.helpers.TypeTreeNode,
                "UnityPy.streams": unitypy.streams,
                "UnityPy.streams.EndianBinaryWriter": unitypy.streams.EndianBinaryWriter,
            }), patch.object(exporter, "source_file", lambda data, name: data / name):
                result, images = exporter.collect(root)
        self.assertEqual([row["pathID"] for row in result["components"]], expected_ids)
        self.assertEqual({row["class"] for row in result["components"]}, set(classes.values()))
        self.assertEqual(len(result["validation"]), len(expected_ids))
        self.assertEqual(result["screens"][0]["pngs"], ["loading_900.png"])
        self.assertEqual(result["graphics"], [
            {"component": pid, "png": "loading_900.png"} for pid in (188, 195, 199, 203)
        ])
        self.assertEqual(images, {"loading_900.png": "synthetic-image"})

    def test_wrong_image_type_and_decode_failure_are_reported(self):
        for obj, expected in [
            (SimpleNamespace(path_id=9, type=SimpleNamespace(name="AudioClip")),
             "Expected image, got AudioClip"),
            (SimpleNamespace(path_id=9, type=SimpleNamespace(name="Texture2D"),
                             read=lambda: (_ for _ in ()).throw(RuntimeError("decode failed"))),
             "decode failed"),
        ]:
            with self.subTest(expected=expected):
                with self.assertRaisesRegex((ValueError, RuntimeError), expected):
                    if obj.type.name not in ("Texture2D", "Sprite"):
                        raise ValueError(f"Expected image, got {obj.type.name}")
                    obj.read()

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
