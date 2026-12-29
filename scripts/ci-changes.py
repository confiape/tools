#!/usr/bin/env python3
"""Tells ci.yml which of its jobs the changed files need. Usage: ci-changes.py [test]

It writes `test=true|false`, and the same for clippy and smoke, in $GITHUB_OUTPUT. When in doubt, everything
runs: a file that no rule knows, no files at all, or a commit that is not there. If this script fails, ci.yml
runs everything too.
"""
import json
import os
import subprocess
import sys
from fnmatch import fnmatchcase

ALL = {"test", "clippy", "smoke"}
# The first one that matches decides. `*` also matches folders. What is not here needs everything, such as
# Cargo.lock, ci.yml and this file.
RULES = [
    # Even a document: the code can include it.
    ("core/*", ALL),
    ("app/*", ALL),
    # `smoke` only opens the window.
    ("cli/*", {"test", "clippy"}),
    # It is not in the workspace, and it is made by hand.
    ("listener/*", set()),
    ("docs/*", set()),
    (".claude/*", set()),
    ("*.md", set()),
    (".github/ISSUE_TEMPLATE/*", set()),
    # These have their own workflows, and nothing of them is compiled on Linux.
    ("android/*", set()),
    ("packaging/*", set()),
    (".github/workflows/packages.yml", set()),
    (".github/workflows/transfer.yml", set()),
    (".github/workflows/windows.yml", set()),
    ("scripts/ui-tests/linux/*", {"smoke"}),
    ("scripts/ui-tests/tools.py", {"smoke"}),
    ("scripts/ui-tests/android/*", set()),
    ("scripts/ui-tests/windows/*", set()),
    ("scripts/ui-tests/relay.py", set()),
    ("scripts/ui-tests/transfer.py", set()),
    ("scripts/ui-tests/transfer.sh", set()),
    # They make the packages, or a person runs them.
    ("scripts/android-env.sh", set()),
    ("scripts/android.sh", set()),
    ("scripts/isolated-network.sh", set()),
    ("scripts/licenses.py", set()),
    ("scripts/listener.sh", set()),
    ("scripts/linux.sh", set()),
    ("scripts/ocr-models.py", set()),
    ("scripts/setup.ps1", set()),
    ("scripts/setup.sh", set()),
    ("scripts/task.sh", set()),
    ("scripts/windows.sh", set()),
]


def needs(path):
    return next((jobs for pattern, jobs in RULES if fnmatchcase(path, pattern)), ALL)


def decide(paths):
    return set().union(*map(needs, paths)) if paths else ALL


def git(*arguments):
    return subprocess.run(["git", *arguments], check=True, stdout=subprocess.PIPE, text=True).stdout


def changed(event, before):
    """The changed files, or none if it cannot know them. A renamed file counts with both names."""
    if event == "pull_request":
        # GitHub checks out the merge with the base, which is its first parent.
        git("rev-parse", "--verify", "HEAD^2")
        base = "HEAD^1"
    elif event == "push" and before.strip("0"):
        base = before
        try:
            git("fetch", "--quiet", "--depth=1", "origin", base)
        except subprocess.CalledProcessError:
            return []
    else:
        return []
    return [path for path in git("diff", "--name-only", "--no-renames", "-z", base, "HEAD").split("\0") if path]


def test():
    everything, nothing, smoke = "clippy smoke test", "", "smoke"
    for paths, expected in [
        (["README.md", "docs/decisiones/red.md", ".github/pull_request_template.md", ".github/ISSUE_TEMPLATE/tarea.md"], nothing),
        (["core/src/registry.rs"], everything),
        (["app/ui/main.slint"], everything),
        (["core/data/notes.md"], everything),
        (["cli/src/main.rs", "README.md"], "clippy test"),
        (["Cargo.lock"], everything),
        (["rust-toolchain.toml"], everything),
        (["android/launcher.c", "android/app/build.gradle.kts"], nothing),
        (["packaging/windows.rc", "scripts/windows.sh"], nothing),
        (["scripts/ui-tests/linux/smoke.py"], smoke),
        (["scripts/ui-tests/tools.py", "docs/decisiones/red.md"], smoke),
        (["scripts/ui-tests/windows/drag.ps1"], nothing),
        ([".github/workflows/windows.yml"], nothing),
        ([".github/workflows/ci.yml"], everything),
        (["scripts/ci-changes.py"], everything),
        # Mixed: the one that needs the most decides.
        (["README.md", "android/launcher.c", "core/src/lib.rs"], everything),
        # Unknown.
        (["README.md", "new/file.txt"], everything),
        (["scripts/new.sh"], everything),
        (["scripts/ui-tests/new.py"], everything),
        # A file that goes from core to docs.
        (["core/src/red.rs", "docs/red.rs"], everything),
        ([], everything),
    ]:
        found = " ".join(sorted(decide(paths)))
        print(f"{found or 'nothing':18} {' '.join(paths) or '(no files)'}")
        assert found == expected, f"expected: {expected or 'nothing'}"


def main():
    with open(os.environ["GITHUB_EVENT_PATH"]) as file:
        before = json.load(file).get("before") or ""
    paths = changed(os.environ["GITHUB_EVENT_NAME"], before)
    jobs = decide(paths)
    for path in paths:
        print(f"{' '.join(sorted(needs(path))) or 'nothing':18} {path}")
    print("Runs:", " ".join(sorted(jobs)) or "nothing", "" if paths else "(the changed files are not known)")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        output.writelines(f"{job}={'true' if job in jobs else 'false'}\n" for job in sorted(ALL))


test() if sys.argv[1:] == ["test"] else main()
