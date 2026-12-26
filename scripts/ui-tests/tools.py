"""Lists the tools of core/src/registry.rs as JSON. With "android", only those that it has."""
import json
import pathlib
import re
import sys

source = (pathlib.Path(__file__).resolve().parents[2] / "core/src/registry.rs").read_text(encoding="utf-8")
tools = []
for match in re.finditer(r'(#\[cfg\(not\(target_os = "android"\)\)\]\s*)?Tool \{\s*id: "([^"]+)",\s*name: "([^"]+)"', source):
    if not (match[1] and "android" in sys.argv):
        tools.append({"id": match[2], "name": match[3]})
print(json.dumps(tools, ensure_ascii=False))
