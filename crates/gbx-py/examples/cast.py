"""Morphology on top of the Rust core: a whole cast in Python.

This is what phase 10's gate asks for. No geometry is written here — what
Python does is vary numbers and ask the engine.

    cargo build --release -p gbx-py
    cp target/release/gbxmesh.dll out/py/gbxmesh.pyd     # .so on Linux
    python crates/gbx-py/examples/cast.py
"""

import json
import pathlib
import sys

# The example finds the built module by itself, so it runs without installing
# anything and without depending on PYTHONPATH — which Python's isolated mode
# ignores.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "out" / "py"))

import gbxmesh  # noqa: E402

OUT = pathlib.Path("out/py")
OUT.mkdir(parents=True, exist_ok=True)

# Every person is a sheet of measurements. The body comes out of the same
# generator, so the meshes are the same one, vertex by vertex — which is what
# lets the difference between two of them be treated as a morph target.
CAST = {
    "guard":      dict(height=1.92, shoulders=1.22, chest=1.18, arm=1.20, leg=1.08),
    "runner":     dict(height=1.68, shoulders=0.92, chest=0.90, waist=0.82, arm=0.82),
    "accountant": dict(height=1.74, chest=1.10, waist=1.30, hips=1.18),
    "boy":        dict(height=1.32, head=1.22, shoulders=0.78, arm=0.80, leg=0.84),
    "giant":      dict(height=2.25, head=0.86, shoulders=1.45, chest=1.35, arm=1.45),
}


def main():
    print(f"gbxmesh {gbxmesh.version()} — parallel: {gbxmesh.parallel()}")
    lines = []
    for name, sheet in CAST.items():
        m = gbxmesh.body(sides=12, **sheet)
        (_, low, _), (_, high, _) = m.bounds
        report = json.loads(m.inspect())["meta"]["body"]
        (OUT / f"{name}.glb").write_bytes(m.glb())
        (OUT / f"{name}.png").write_bytes(m.render(view="front", size=320))
        lines.append(
            f"  {name:<11} {m.triangles:>5} tri  "
            f"measured height {high - low:.2f} m  "
            f"{report['heads_tall']:.1f} heads"
        )
    print("\n".join(lines))

    # They all have the SAME vertex count: it is the property the morph uses.
    counts = {gbxmesh.body(sides=12, **v).vertices for v in CAST.values()}
    assert len(counts) == 1, f"different meshes: {counts}"
    print(f"\n{len(CAST)} bodies, {counts.pop()} vertices each — the same mesh")

    # And the text path is still there, for what the shortcut does not cover.
    scene = gbxmesh.build(
        "part ground\n  plane w=4 d=4 color=#8A9170\n"
        "part marker\n  cylinder r=0.1 h=2 seg=12 color=#C0B090\n  move 0 1 0\n"
        "model weld\n"
    )
    print(f"and a scene through `.gbx`: {scene.triangles} triangles")


main()
