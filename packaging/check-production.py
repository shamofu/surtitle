# SPDX-License-Identifier: GPL-3.0-or-later
import re
import subprocess


graph = subprocess.check_output(
    [
        "cargo", "tree", "--color", "never", "--locked", "--package", "surtitle", "--no-default-features",
        "--edges", "normal,build", "--prefix", "none", "--format", "{p}|{f}",
    ],
    encoding="utf-8",
)
browser_runtime = re.compile(
    r"(?:electron|tauri|wry|webview2?|web-view|webkit2gtk|webkit6|cef|libcef)(?:[-_].+)?"
)
development_features = {"development-validation", "e2e-fixtures", "e2e-test", "test-support"}
packages = set()
for row in graph.splitlines():
    match = re.fullmatch(r"(\S+) v.*\|(\S*)(?: \(\*\))?", row)
    if not match:
        raise SystemExit(f"Unrecognized cargo tree row: {row}")
    name, features = match.groups()
    packages.add(name)
    if browser_runtime.fullmatch(name):
        raise SystemExit(f"Browser runtime dependency in production graph: {name}")
    if name == "surtitle-ai-validation":
        raise SystemExit(f"Development CLI in production graph: {name}")
    for feature in features.split(","):
        if feature in development_features:
            raise SystemExit(f"Development-only feature in production graph: {name}/{feature}")
if not {"surtitle", "surtitle-ai"} <= packages:
    raise SystemExit("Production graph is missing surtitle or surtitle-ai.")
