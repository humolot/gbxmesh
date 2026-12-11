"""Imports a GLB into Blender and reports what actually arrived.

    blender --background --python tools/inspect_glb.py -- out.json file.glb [...]

The point is not "the file opens". It is whether what the engine PROMISED is
there and WORKS: a bone with its name, a weight on every vertex, an animation
that moves the mesh, a morph target that deforms it, a texture bound to the
material. An importer silently accepts a great deal of incomplete work, and
the engine's own report cannot see any of it — it describes what it wrote,
not what the other side read.

One precaution that cost a wrong hypothesis: the importer creates a 42-vertex
icosphere as the bones' DISPLAY SHAPE, hidden, in the `glTF_not_exported`
collection. Counting it made it look as though 42 of the model's vertices had
been left unweighted. It was the instrument that was wrong, not the file.
"""

import json
import sys

import bpy

OCULTA = "glTF_not_exported"


def do_modelo(o):
    """Objetos que vieram do arquivo, sem os auxiliares do importador."""
    return all(c.name != OCULTA for c in o.users_collection)


def posicoes(ob, deps):
    """Evaluated positions: with modifiers and pose applied."""
    aval = ob.evaluated_get(deps)
    m = aval.to_mesh()
    p = [tuple(ob.matrix_world @ v.co) for v in m.vertices]
    aval.to_mesh_clear()
    return p


def maior_deslocamento(a, b):
    return max(
        (sum((x - y) ** 2 for x, y in zip(p, q)) ** 0.5 for p, q in zip(a, b)),
        default=0.0,
    )


def relatar(caminho):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    try:
        bpy.ops.import_scene.gltf(filepath=caminho)
    except Exception as e:  # noqa: BLE001
        return {"file": caminho, "imported": False, "error": str(e)}

    cena = bpy.context.scene
    deps = bpy.context.evaluated_depsgraph_get()
    malhas = [o for o in bpy.data.objects if o.type == "MESH" and do_modelo(o)]
    armaduras = [o for o in bpy.data.objects if o.type == "ARMATURE" and do_modelo(o)]
    for o in malhas:
        o.data.calc_loop_triangles()

    sem_peso = {}
    soma_grupos = com_peso = 0
    for o in malhas:
        n = 0
        for v in o.data.vertices:
            g = [x for x in v.groups if x.weight > 1e-6]
            if g:
                com_peso += 1
                soma_grupos += len(g)
            else:
                n += 1
        if n:
            sem_peso[o.name] = n

    ossos = [b.name for a in armaduras for b in a.data.bones]

    # Animação: não basta existir. Aplica cada ação num quadro do meio e mede
    # se a malha de fato se mexeu. Canal que existe e não move é canal morto.
    descanso = {o.name: posicoes(o, deps) for o in malhas}
    acoes = []
    for a in bpy.data.actions:
        canais = 0
        if hasattr(a, "fcurves"):
            canais = len(a.fcurves)
        else:
            for camada in getattr(a, "layers", []):
                for faixa in getattr(camada, "strips", []):
                    for saco in getattr(faixa, "channelbags", []):
                        canais += len(saco.fcurves)
        ini, fim = a.frame_range
        for arm in armaduras:
            if not arm.animation_data:
                arm.animation_data_create()
            arm.animation_data.action = a
            if hasattr(a, "slots") and len(a.slots):
                try:
                    arm.animation_data.action_slot = a.slots[0]
                except Exception:  # noqa: BLE001
                    pass
        cena.frame_set(int((ini + fim) / 2))
        deps = bpy.context.evaluated_depsgraph_get()
        mov = max(
            (maior_deslocamento(descanso[o.name], posicoes(o, deps)) for o in malhas),
            default=0.0,
        )
        cena.frame_set(int(ini))
        acoes.append(
            {
                "name": a.name,
                "fcurves": canais,
                "frames": [ini, fim],
                "max_move_m": round(mov, 4),
            }
        )
    for arm in armaduras:
        if arm.animation_data:
            arm.animation_data.action = None
    deps = bpy.context.evaluated_depsgraph_get()

    # Alvos de morph: cada um a um, com peso cheio, medindo o quanto move.
    formas = []
    for o in malhas:
        sk = o.data.shape_keys
        if not sk:
            continue
        chaves = list(sk.key_blocks)[1:]
        for k in chaves:
            k.value = 0.0
        base = posicoes(o, bpy.context.evaluated_depsgraph_get())
        for k in chaves:
            k.value = 1.0
            d = bpy.context.evaluated_depsgraph_get()
            formas.append(
                {
                    "mesh": o.name,
                    "key": k.name,
                    "max_move_m": round(maior_deslocamento(base, posicoes(o, d)), 4),
                }
            )
            k.value = 0.0

    materiais = []
    vistos = set()
    for o in malhas:
        for slot in o.material_slots:
            m = slot.material
            if not m or m.name in vistos:
                continue
            vistos.add(m.name)
            imgs = [
                {"name": n.image.name, "size": list(n.image.size)}
                for n in (m.node_tree.nodes if m.use_nodes else [])
                if n.type == "TEX_IMAGE" and n.image
            ]
            materiais.append({"name": m.name, "images": imgs})

    return {
        "file": caminho.rsplit("/", 1)[-1],
        "imported": True,
        "meshes": len(malhas),
        "vertices": sum(len(o.data.vertices) for o in malhas),
        "triangles": sum(len(o.data.loop_triangles) for o in malhas),
        "armatures": len(armaduras),
        "bones": len(ossos),
        "bone_names": ossos[:6],
        "vertices_without_weight": sem_peso,
        "mean_groups_per_weighted_vertex": round(soma_grupos / com_peso, 3) if com_peso else 0,
        "actions": acoes,
        "shape_keys": formas,
        "materials": materiais,
        "meshes_with_uv": sum(1 for o in malhas if o.data.uv_layers),
        "meshes_with_vertex_color": sum(1 for o in malhas if o.data.color_attributes),
    }


def main():
    # O relatório vai para ARQUIVO, não para a saída padrão: o Blender escreve
    # o próprio log nela, intercalado, e separar os dois depois é trabalho
    # inútil que falha de formas interessantes.
    args = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    destino, entradas = args[0], args[1:]
    with open(destino, "w", encoding="utf-8") as f:
        json.dump([relatar(a) for a in entradas], f, ensure_ascii=False, indent=1)
    print(f"relatorio em {destino}")


main()
