"""Opens every tool from the search and checks that it draws its controls."""
import json
import subprocess
import time

from driver import *

tools = json.loads(subprocess.run(["python3", "-I", HERE + "/../tools.py"], check=True, capture_output=True, text=True).stdout)
app = start()
before = memory()
failed = 0
for tool in tools:
    key("k", "Control_L")
    wait(lambda: find("Buscar herramienta", "entry") or find("Buscar herramienta", "text"))
    clipboard(tool["name"])
    key("v", "Control_L")
    wait(lambda: tool["name"] in names("list item"))
    key("Return")
    try:
        wait(lambda: not find("Buscar herramienta", "entry") and app.poll() is None and tool["name"] in texts(), 5)
        time.sleep(0.3)
        controls = [name for role in ("button", "push button", "entry", "text", "check box", "radio button", "combo box") for name in names(role)]
        assert len(controls) > 5, controls
    except (AssertionError, TimeoutError) as error:
        failed += 1
        print("FAIL", tool["id"], error)
print(f"{len(tools) - failed} of {len(tools)} tools opened. Memory (private, PSS): {before} MB before, {memory()} MB after")
stop()
sys.exit(failed > 0)
