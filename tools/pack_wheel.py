"""Packs the Python module into a wheel, using only the standard library.

    cargo build --release -p gbx-py
    python tools/pack_wheel.py

A wheel is a zip with a name and three metadata files. Producing one needs
neither maturin nor setuptools, and here that matters: the project's promise
is "without installing a thousand things", and it would be strange for the
packaging tool to break it.

**What this does NOT do**, and the difference is large: one wheel per
platform, only for the machine that built it. Real distribution — Windows,
macOS, Linux manylinux, several architectures — is maturin with a CI matrix,
and this repository has no CI at all. This proves the module packs and
installs; it does not replace that.

Because the module is compiled against Python's stable ABI (`abi3-py39`), the
same wheel serves 3.9 onwards, which already removes one dimension of the
matrix.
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
        f"could not find the library in {saida}. Run `cargo build --release -p gbx-py` first."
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
        "Summary: the gbxmesh geometry engine, with its core in Rust\n"
        "License: MIT\n"
        "Requires-Python: >=3.9\n"
        "Description-Content-Type: text/markdown\n"
        "\n"
        "See `docs/gbx-language.md` in the repository.\n"
    )
    wheel = (
        "Wheel-Version: 1.0\n"
        "Generator: gbxmesh/tools/pack_wheel.py\n"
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
    print(f"module: {nome_modulo}  |  tag: {tag}")
    print(f"built by python: {sys.version.split()[0]} on {platform.machine()}")


main()
