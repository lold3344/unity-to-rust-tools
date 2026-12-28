"""Recover the installed level0 loading UI. Outputs must stay outside repositories.

Uses UnityPy 1.25.4 and TypeTreeGeneratorAPI 0.0.10. Every managed
component is decoded in full and must re-encode byte-identically.
"""
import argparse
import json
import sys
import tempfile
from pathlib import Path

try:
    from export_ksp_menu import (ExportError, convert_schema, roundtrip_record, validate_roundtrips,
                                 validate_paths, source_file, pointer_file)
except ImportError:
    from scripts.export_ksp_menu import (ExportError, convert_schema, roundtrip_record, validate_roundtrips,
                                         validate_paths, source_file, pointer_file)


def lookup_object(environment, path_id, *, file_name):
    try:
        return environment.objects[path_id]
    except (KeyError, TypeError) as exc:
        raise ValueError(f"Missing object reference {file_name}:{path_id}") from exc


def collect(root):
    import UnityPy
    from UnityPy.helpers.Tpk import get_typetree_node
    from UnityPy.helpers.TypeTreeGenerator import TypeTreeGenerator
    from UnityPy.helpers.TypeTreeHelper import write_typetree
    from UnityPy.helpers.TypeTreeNode import TypeTreeNode
    from UnityPy.streams.EndianBinaryWriter import EndianBinaryWriter

    data = root / 'KSP_x64_Data'
    environments = {}

    def file(name):
        if name not in environments:
            environments[name] = UnityPy.load(str(source_file(data, name)))
        return next(iter(environments[name].files.values()))

    scene = file('level0')
    generator = TypeTreeGenerator(scene.unity_version, generator='AssetStudio')
    generator.load_local_dll_folder(str(data / 'Managed'))
    components, validation = [], []
    for pid in [126, 127, 128, 129, 182, 188, 192, 195, 197, 199, 203, 205, 206]:
        obj = lookup_object(scene, pid, file_name='level0')
        script = obj.parse_monobehaviour_head().m_Script.deref_parse_as_object()
        name = (script.m_Namespace + '.' if script.m_Namespace else '') + script.m_ClassName
        node = convert_schema(generator.get_nodes_up(script.m_AssemblyName, name),
                              get_typetree_node(114, obj.version), TypeTreeNode)
        parsed = obj.read_typetree(nodes=node, check_read=True)
        writer = EndianBinaryWriter(endian=obj.reader.endian)
        write_typetree(parsed, node, writer, obj.assets_file)
        validation.append(roundtrip_record(obj.get_raw_data(), writer.bytes,
                          file=scene.name, path_id=pid, fullname=name))
        components.append(dict(pathID=pid, **{'class': name}, data=parsed))
    validate_roundtrips(validation, len(components))
    images, references = {}, []

    def image(pointer):
        try:
            name = pointer_file(scene, pointer)
            path_id = pointer['m_PathID']
        except (KeyError, TypeError, ValueError) as exc:
            raise ValueError(f"Malformed image pointer: {pointer!r}") from exc
        obj = lookup_object(file(name), path_id, file_name=name)
        key = f"loading_{obj.path_id}.png"
        if key not in images:
            if obj.type.name not in ('Texture2D', 'Sprite'):
                raise ValueError(f'Expected image, got {obj.type.name}')
            decoded = obj.read()
            images[key] = decoded.image
            references.append(dict(file=name, pathID=obj.path_id, name=decoded.m_Name, png=key))
        return key

    by_id = {c['pathID']: c['data'] for c in components}
    screens = []
    for state in by_id[206]['screens']:
        screens.append(dict(state, pngs=[image(p) for p in state['screens']]))
    graphics = []
    for pid in [188, 195, 199, 203]:
        d = by_id[pid]
        pointer = d.get('m_Texture', d.get('m_Sprite'))
        graphics.append(dict(component=pid, png=image(pointer) if pointer['m_PathID'] else None))
    return dict(schemaVersion=1, components=components, screens=screens,
                graphics=graphics, imageReferences=references, validation=validation,
                metadata=dict(gameRoot=str(root), unityVersion=scene.unity_version,
                              generatorBackend='AssetStudio')), images


def publish_loading(output, result, images):
    validate_roundtrips(result['validation'], len(result['components']))
    if result.get('schemaVersion') != 1:
        raise ValueError('Unsupported loading export schema version')
    serialized = json.dumps(result, ensure_ascii=False, indent=2)
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output, prefix='.loading-') as temporary:
        stage = Path(temporary)
        for name, image in images.items():
            image.save(stage / name)
        manifest = 'ksp_loading_recovered.json'
        (stage / manifest).write_text(serialized, encoding='utf-8')
        for name in images:
            (stage / name).replace(output / name)
        (stage / manifest).replace(output / manifest)
    return output / manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--game-root', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    args = parser.parse_args()
    root, output = validate_paths(args.game_root, args.output)
    result, images = collect(root)
    manifest = publish_loading(output, result, images)
    print(f'Validated {len(result["validation"])} components; exported {len(images)} images to {output}')


if __name__ == '__main__':
    main()
