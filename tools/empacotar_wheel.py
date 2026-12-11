"""Empacota o módulo Python numa wheel, só com a biblioteca padrão.

    cargo build --release -p gbx-py
    python tools/empacotar_wheel.py

Uma wheel é um zip com nome e três arquivos de metadado. Não precisa de
maturin nem de setuptools para a produzir, e aqui isso importa: a promessa do
projeto é "sem instalar 1000 coisas", e seria estranho que a ferramenta de
empacotar a quebrasse.

**O que isto NÃO faz**, e a diferença é grande: uma wheel por plataforma, só
para a máquina que a construiu. Distribuição de verdade — Windows, macOS,
Linux manylinux, várias arquiteturas — é maturin com uma matriz de CI, e este
repositório não tem CI nenhum. Isto aqui prova que o módulo empacota e
instala; não substitui aquilo.

Como o módulo é compilado contra a ABI estável do Python (`abi3-py39`), a
mesma wheel serve do 3.9 em diante, o que já evita uma dimensão da matriz.
"""

import base64
import hashlib
import pathlib
import platform
import sys
import sysconfig
import zipfile

NOME = "gbxmesh"
VERSAO = "0.1.0"


def tag_plataforma():
    t = sysconfig.get_platform().replace("-", "_").replace(".", "_")
    return t


def construido():
    """O artefato que o cargo acabou de produzir, com o nome que o Python quer."""
    raiz = pathlib.Path(__file__).resolve().parents[1]
    saida = raiz / "target" / "release"
    for bruto, final in [
        ("gbxmesh.dll", "gbxmesh.pyd"),
        ("libgbxmesh.so", "gbxmesh.so"),
        ("libgbxmesh.dylib", "gbxmesh.so"),
    ]:
        p = saida / bruto
        if p.exists():
            return p, final
    raise SystemExit(
        f"não achei a biblioteca em {saida}. Rode `cargo build --release -p gbx-py` antes."
    )


def main():
    raiz = pathlib.Path(__file__).resolve().parents[1]
    origem, nome_modulo = construido()
    tag = f"cp39-abi3-{tag_plataforma()}"
    dist = raiz / "dist"
    dist.mkdir(exist_ok=True)
    destino = dist / f"{NOME}-{VERSAO}-{tag}.whl"

    info = f"{NOME}-{VERSAO}.dist-info"
    metadata = (
        "Metadata-Version: 2.1\n"
        f"Name: {NOME}\n"
        f"Version: {VERSAO}\n"
        "Summary: motor de geometria gbxmesh, com o núcleo em Rust\n"
        "License: MIT\n"
        "Requires-Python: >=3.9\n"
        "Description-Content-Type: text/markdown\n"
        "\n"
        "Veja `docs/gbx-language.md` no repositório.\n"
    )
    wheel = (
        "Wheel-Version: 1.0\n"
        "Generator: gbxmesh/tools/empacotar_wheel.py\n"
        "Root-Is-Purelib: false\n"
        f"Tag: {tag}\n"
    )

    registros = []

    def guardar(z, arco, dados):
        z.writestr(arco, dados)
        h = base64.urlsafe_b64encode(hashlib.sha256(dados).digest()).rstrip(b"=").decode()
        registros.append(f"{arco},sha256={h},{len(dados)}")

    with zipfile.ZipFile(destino, "w", zipfile.ZIP_DEFLATED) as z:
        guardar(z, nome_modulo, origem.read_bytes())
        guardar(z, f"{info}/METADATA", metadata.encode())
        guardar(z, f"{info}/WHEEL", wheel.encode())
        # O RECORD se lista sem hash: ele não pode conter o próprio resumo.
        registros.append(f"{info}/RECORD,,")
        z.writestr(f"{info}/RECORD", "\n".join(registros) + "\n")

    tamanho = destino.stat().st_size
    print(f"{destino}  ({tamanho/1024:.0f} KB)")
    print(f"módulo: {nome_modulo}  |  tag: {tag}")
    print(f"python que construiu: {sys.version.split()[0]} em {platform.machine()}")


main()
