"""Summarize a unity-parse NDJSON export: scene tree, key components, GUID usage.

Usage: python summarize_ndjson.py <scene.full.json>
The input is NDJSON (one object per line) as produced by
`unity-parse parse <scene.unity> --full --limit 0`. Each line is
{"path","class","file_id","line","data":{...}}; this script rebuilds the
{documents:[...]} structure the original summarize.py expects.
"""
import json
import sys
import io
from pathlib import Path
from collections import Counter

sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding="utf-8")


def main() -> None:
    src = Path(sys.argv[1])
    name = src.name[: -len(".full.json")] if src.name.endswith(".full.json") else src.stem
    out_dir = src.parent
    out_tree = out_dir / f"{name}.tree.txt"
    out_objects = out_dir / f"{name}.objects.txt"
    out_monos = out_dir / f"{name}.monobehaviours.txt"
    out_stats = out_dir / f"{name}.stats.txt"

    docs = []
    for line in src.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        data = row.get("data")
        if not isinstance(data, dict):
            continue
        # NDJSON row: {"class": X, "file_id": N, "data": {"": {"ClassName": {...}}}}
        cls = row.get("class")
        anchor = row.get("file_id")
        inner = data.get("") if set(data.keys()) == {""} else data
        if isinstance(inner, dict) and cls in inner:
            fields = inner[cls]
        else:
            fields = inner
        docs.append({"objectName": cls, "anchor": anchor, "data": fields})

    def body_of(doc):
        d = doc.get("data")
        return d if isinstance(d, dict) else {}

    def field(body, key):
        v = body.get(key)
        return v if isinstance(v, dict) else None

    def file_id_of(node):
        if not isinstance(node, dict):
            return None
        v = node.get("fileID")
        return v if isinstance(v, int) else None

    objects = {}
    for doc in docs:
        objects[doc["anchor"]] = (doc["objectName"], body_of(doc))

    go_info = {}
    transforms = {}
    for anchor, (cls, body) in objects.items():
        if cls == "GameObject":
            go_name = body.get("m_Name")
            comps = []
            mc = body.get("m_Component")
            if isinstance(mc, list):
                for entry in mc:
                    if isinstance(entry, dict):
                        c = entry.get("component")
                        fid = file_id_of(c)
                        if fid:
                            comps.append(fid)
            go_info[anchor] = {"name": go_name, "component_ids": comps}
        elif cls in ("Transform", "RectTransform"):
            transforms[anchor] = {
                "father": file_id_of(field(body, "m_Father")),
                "go": file_id_of(field(body, "m_GameObject")),
                "children": [
                    file_id_of(c)
                    for c in (body.get("m_Children") or [])
                    if file_id_of(c)
                ],
                "class": cls,
            }

    lines = []

    def go_label(ga):
        info = go_info.get(ga) or {}
        return info.get("name") or f"<go:{ga}>"

    def visit(t_anchor, depth):
        t = transforms.get(t_anchor)
        if not t:
            return
        ga = t["go"]
        label = go_label(ga)
        comps = []
        for cid in (go_info.get(ga, {}) or {}).get("component_ids", []):
            if cid == t_anchor:
                continue
            c, _ = objects.get(cid, ("?", None))
            if c in ("Transform", "RectTransform"):
                continue
            comps.append(c)
        comp_s = f" [{', '.join(comps)}]" if comps else ""
        lines.append("  " * depth + f"{label}{comp_s}")
        for ch in t["children"]:
            visit(ch, depth + 1)

    roots = [a for a, t in transforms.items() if not t["father"] or t["father"] == 0]
    lines.append(
        f"# Scene tree ({len(roots)} roots, {len(go_info)} GameObjects, {len(transforms)} Transforms/RectTransforms)"
    )
    for r in sorted(roots, key=lambda a: go_label(transforms[a]["go"]).lower()):
        visit(r, 0)
    out_tree.write_text("\n".join(lines), encoding="utf-8")

    go_lines = ["# All GameObjects (anchor, name, components)"]
    for ga in sorted(go_info, key=lambda a: (go_info[a].get("name") or "")):
        info = go_info[ga]
        comps = [objects.get(cid, ("?", None))[0] for cid in info["component_ids"]]
        go_lines.append(f"{ga}\t{info.get('name')}\t{', '.join(comps)}")
    out_objects.write_text("\n".join(go_lines), encoding="utf-8")

    mono_lines = ["# MonoBehaviour components (fileID, GameObject, script GUID)"]
    guids_used = Counter()
    for anchor, (cls, body) in objects.items():
        if cls != "MonoBehaviour":
            continue
        script = field(body, "m_Script") or {}
        go_fid = file_id_of(field(body, "m_GameObject"))
        gname = go_label(go_fid) if go_fid in go_info else f"<external:{go_fid}>"
        sg = script.get("guid") or "<?no-guid>"
        guids_used[sg] += 1
        mono_lines.append(f"{anchor}\ton {gname}\tscript_guid={sg}")
    out_monos.write_text("\n".join(mono_lines), encoding="utf-8")

    stat = []
    stat.append(f"file: {src.name}")
    stat.append(f"documents: {len(docs)}")
    stat.append(f"GameObjects: {len(go_info)}")
    stat.append(f"Transforms: {sum(1 for t in transforms.values() if t['class']=='Transform')}")
    stat.append(f"RectTransforms: {sum(1 for t in transforms.values() if t['class']=='RectTransform')}")
    cls_cnt = Counter(cls for cls, _ in objects.values())
    stat.append("objects by class:")
    for n, c in cls_cnt.most_common():
        stat.append(f"  {n}: {c}")
    stat.append("")
    stat.append("distinct MonoBehaviour script GUIDs:")
    for g, c in guids_used.most_common():
        stat.append(f"  {g}: {c}x")
    out_stats.write_text("\n".join(stat), encoding="utf-8")
    print(f"{name}: {len(docs)} docs, {len(go_info)} GOs, {len(roots)} roots")


if __name__ == "__main__":
    main()
