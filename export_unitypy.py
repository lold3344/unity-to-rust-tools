import UnityPy
import json
import sys
from pathlib import Path

def export_scene(scene_path, out_path):
    env = UnityPy.load(scene_path)
    objects = []
    for obj in env.objects:
        data = {
            "path_id": obj.path_id,
            "type": obj.type.name,
            "class_id": obj.type_id,
        }
        try:
            tree = obj.read_typetree()
            data["fields"] = tree
        except Exception as e:
            data["error"] = str(e)
        objects.append(data)
    
    Path(out_path).parent.mkdir(parents=True, exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(objects, f, indent=2, ensure_ascii=False, default=str)
    print(f"Exported {len(objects)} objects to {out_path}")

if __name__ == "__main__":
    scene_path = sys.argv[1] if len(sys.argv) > 1 else r"C:\Steam\steamapps\common\Kerbal Space Program\KSP_x64_Data\level0"
    out_path = sys.argv[2] if len(sys.argv) > 2 else r"C:\Users\lold\Documents\GitHub\unity-to-rust-tools\out\ksploading\ksploading_unitypy.json"
    export_scene(scene_path, out_path)
