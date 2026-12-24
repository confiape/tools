"""Runs a script in the desktop of a QEMU virtual machine, through its guest agent.

guest.py push FILE 'C:\\Users\\Public\\file'     copies a file
guest.py run SCRIPT.ps1 [ARGUMENTS]             runs a PowerShell script that is already there, in the
                                                session of the user who is logged in, and shows its output

VM_AGENT is the socket of the guest agent and VM_USER the user of the desktop."""
import base64
import json
import os
import socket
import sys
import time

WAIT = int(os.environ.get("VM_WAIT", "300"))


def call(command, **arguments):
    with socket.socket(socket.AF_UNIX) as stream:
        stream.settimeout(20)
        stream.connect(os.environ["VM_AGENT"])
        stream.sendall(json.dumps({"execute": command, "arguments": arguments}).encode() + b"\n")
        answer = b""
        while not answer.endswith(b"\n"):
            answer += stream.recv(65536)
    answer = json.loads(answer.strip(b"\xff"))
    if "error" in answer:
        sys.exit(str(answer["error"]))
    return answer["return"]


def powershell(script):
    start = "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=[Text.Encoding]::UTF8;"
    encoded = base64.b64encode((start + script).encode("utf-16le")).decode()
    pid = call("guest-exec", path="powershell.exe", arg=["-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded], **{"capture-output": True})["pid"]
    end = time.time() + WAIT + 20
    while time.time() < end:
        status = call("guest-exec-status", pid=pid)
        if status["exited"]:
            return "".join(base64.b64decode(status.get(name, "")).decode("utf-8", "replace") for name in ("out-data", "err-data"))
        time.sleep(0.5)
    return "It did not end in time"


def push(source, target):
    with open(source, "rb") as file:
        content = file.read()
    # Without this mark, Windows PowerShell does not read a script as UTF-8.
    if source.endswith(".ps1") and not content.startswith(b"\xef\xbb\xbf"):
        content = b"\xef\xbb\xbf" + content
    handle = call("guest-file-open", path=target, mode="wb")
    for start in range(0, len(content), 48000):
        call("guest-file-write", handle=handle, **{"buf-b64": base64.b64encode(content[start : start + 48000]).decode()})
    call("guest-file-close", handle=handle)


def run(script, *arguments):
    """The agent is a service, without a desktop. A scheduled task runs in the one of the user."""
    log = "C:\\Users\\Public\\ui-tests-log.txt"
    line = " ".join([f"& '{script}'", *arguments]) + f" *>&1 | Out-File '{log}' -Encoding utf8"
    encoded = base64.b64encode(line.encode("utf-16le")).decode()
    return powershell(
        f"$user = New-ScheduledTaskPrincipal -UserId '{os.environ['VM_USER']}' -LogonType Interactive\n"
        f"$action = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -Sta -WindowStyle Hidden -ExecutionPolicy Bypass -EncodedCommand {encoded}'\n"
        "Register-ScheduledTask -TaskName ui-tests -Action $action -Principal $user -Force | Out-Null\n"
        f"Remove-Item '{log}' -ErrorAction SilentlyContinue\nStart-ScheduledTask ui-tests\n"
        f"$end = (Get-Date).AddSeconds({WAIT}); do {{ Start-Sleep 1 }} while ((Get-ScheduledTask ui-tests).State -ne 'Ready' -and (Get-Date) -lt $end)\n"
        f"Unregister-ScheduledTask ui-tests -Confirm:$false\nGet-Content '{log}' -Encoding UTF8\n"
    )


if len(sys.argv) == 4 and sys.argv[1] == "push":
    push(sys.argv[2], sys.argv[3])
elif len(sys.argv) >= 3 and sys.argv[1] == "run":
    print(run(*sys.argv[2:]))
else:
    sys.exit(__doc__)
