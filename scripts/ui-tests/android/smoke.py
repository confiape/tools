"""Opens every tool from the search and checks that it draws its controls.
Install before an APK built with INSPECT=1."""
import pathlib
import subprocess
import sys

from driver import *

listing = pathlib.Path(__file__).resolve().parents[1] / "tools.py"
tools = json.loads(subprocess.run(["python3", "-I", str(listing), "android"], check=True, capture_output=True, text=True).stdout)
start()
shell("logcat -c")
failed = 0
for tool in tools:
    try:
        open_tool(tool["name"])
        time.sleep(0.4)
        controls = [node["label"] for node in nodes() if node["role"] in ("button", "textinput", "checkbox", "radiobutton", "combobox")]
        assert len(controls) > 3, controls  # Three are of the bar.
    except (AssertionError, TimeoutError, OSError) as error:
        failed += 1
        print("FAIL", tool["id"], error)
crashes = [line for line in shell("logcat -d").splitlines() if "FATAL" in line or "panicked" in line]
print(f"{len(tools) - failed} of {len(tools)} tools opened, {len(crashes)} crashes. Memory (PSS): {memory()} MB")
sys.exit(failed > 0 or bool(crashes))
