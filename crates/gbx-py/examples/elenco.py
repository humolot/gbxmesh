"""Morfologia sobre o núcleo Rust: um elenco inteiro em Python.

É o que o portão da fase 10 pede. Nenhuma geometria é escrita aqui — o que
Python faz é variar números e pedir ao motor.

    cargo build --release -p gbx-py
    cp target/release/gbxmesh.dll out/py/gbxmesh.pyd     # .so no Linux
    python crates/gbx-py/examples/elenco.py
"""

import json
import pathlib
import sys

# O exemplo acha o módulo construído sozinho, para rodar sem instalar nada e
# sem depender de PYTHONPATH — que o modo isolado do Python ignora.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "out" / "py"))

import gbxmesh  # noqa: E402

SAIDA = pathlib.Path("out/py")
SAIDA.mkdir(parents=True, exist_ok=True)

# Cada pessoa é uma ficha de medidas. O corpo sai do mesmo gerador, então as
# malhas são a mesma, vértice a vértice — é o que permite tratar a diferença
# entre duas delas como alvo de morph.
ELENCO = {
    "guarda":    dict(height=1.92, shoulders=1.22, chest=1.18, arm=1.20, leg=1.08),
    "corredora": dict(height=1.68, shoulders=0.92, chest=0.90, waist=0.82, arm=0.82),
    "contador":  dict(height=1.74, chest=1.10, waist=1.30, hips=1.18),
    "garoto":    dict(height=1.32, head=1.22, shoulders=0.78, arm=0.80, leg=0.84),
    "gigante":   dict(height=2.25, head=0.86, shoulders=1.45, chest=1.35, arm=1.45),
}


def main():
    print(f"gbxmesh {gbxmesh.version()} — paralelo: {gbxmesh.parallel()}")
    linhas = []
    for nome, medidas in ELENCO.items():
        m = gbxmesh.body(sides=12, **medidas)
        (_, baixo, _), (_, alto, _) = m.bounds
        relatorio = json.loads(m.inspect())["meta"]["body"]
        (SAIDA / f"{nome}.glb").write_bytes(m.glb())
        (SAIDA / f"{nome}.png").write_bytes(m.render(view="front", size=320))
        linhas.append(
            f"  {nome:<10} {m.triangles:>5} tri  "
            f"altura medida {alto - baixo:.2f} m  "
            f"{relatorio['heads_tall']:.1f} cabeças"
        )
    print("\n".join(linhas))

    # Todos têm a MESMA contagem de vértices: é a propriedade que o morph usa.
    contagens = {gbxmesh.body(sides=12, **v).vertices for v in ELENCO.values()}
    assert len(contagens) == 1, f"malhas diferentes: {contagens}"
    print(f"\n{len(ELENCO)} corpos, {contagens.pop()} vértices cada — a mesma malha")

    # E o caminho de texto continua lá, para o que o atalho não cobre.
    cena = gbxmesh.build(
        "part chao\n  plane w=4 d=4 color=#8A9170\n"
        "part marco\n  cylinder r=0.1 h=2 seg=12 color=#C0B090\n  move 0 1 0\n"
        "model weld\n"
    )
    print(f"e uma cena por `.gbx`: {cena.triangles} triângulos")


main()
