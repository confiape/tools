#!/usr/bin/env python3
"""Writes target/LICENCIAS.txt: the license of every library in the program.
Fails if one of them cannot be used here. Usage: licenses.py TARGET"""
import collections
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parent.parent
target = sys.argv[1]
ALLOWED = {
    "0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "CDLA-Permissive-2.0", "IJG",
    "ISC", "LicenseRef-Slint-Royalty-free-2.0", "MIT", "MIT-0", "MPL-2.0", "NCSA", "OpenSSL", "Unicode-3.0", "Unlicense", "Zlib", "bzip2-1.0.6",
}

NAMES = re.compile(r"(?i)(licen[cs]e|copying|copyright|notice|patents)")


def run(*command):
    return subprocess.run(command, cwd=root, check=True, capture_output=True, text=True).stdout


def allowed(expression):
    """Evaluates an SPDX expression: AND needs every part, OR only one."""
    tokens = re.findall(r"\(|\)|[^\s()]+(?: WITH [^\s()]+)?", expression.replace("/", " OR "))
    python = " ".join({"AND": "and", "OR": "or", "(": "(", ")": ")"}.get(token, str(token in ALLOWED)) for token in tokens)
    return bool(python) and eval(python, {"__builtins__": {}})


tree = run("cargo", "tree", "--locked", "-p", "tools-slint", "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}|{l}")
packages = {(p["name"], p["version"]): p for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]}
used = {}
for line in tree.splitlines():
    name, version = line.split("|")[0].split()[:2]
    if not name.startswith("tools-"):
        used[name, version.lstrip("v")] = packages[name, version.lstrip("v")]

texts = collections.defaultdict(list)
refused = []
for (name, version), package in sorted(used.items()):
    folder = pathlib.Path(package["manifest_path"]).parent
    expression = package["license"] or ""
    if not allowed(expression):
        refused.append(f"{name} {version}: {expression!r}")
    files = [file for file in sorted(folder.iterdir()) if NAMES.match(file.name) and file.is_file()]
    # Code and fonts of others that the package carries.
    files += [file for name in ("vendor", "assets", "libdeflate") if (folder / name).is_dir() for file in sorted((folder / name).iterdir()) if NAMES.match(file.name)]
    # The GPL is only one of the choices that Slint gives.
    for file in [file for file in files if "GPL" not in file.name.upper()] or [None]:
        text = file.read_text(errors="replace").strip() if file else f"Licencia {expression}. El paquete no trae su texto."
        if f"{name} {version}" not in texts[text]:
            texts[text].append(f"{name} {version}")
if refused:
    sys.exit("Licenses not allowed:\n" + "\n".join(refused))

out = ["Tools Slint usa estas bibliotecas de otras personas. Gracias a todas.", ""]
out += [f"{name} {version}: {package['license']}" for (name, version), package in sorted(used.items())]
out += ["", (root / "core/data/js/LICENSES.txt").read_text().strip()]
out += ["", (root / "core/data/ocr/LICENSE.txt").read_text().strip()]
for text, names in texts.items():
    out += ["", "=" * 80, ", ".join(names), "", text]
path = root / "target/LICENCIAS.txt"
path.parent.mkdir(exist_ok=True)
path.write_text("\n".join(out) + "\n")
print(f"{path}: {len(used)} libraries, {path.stat().st_size // 1024} KB")
