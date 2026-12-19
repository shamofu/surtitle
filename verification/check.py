"""Check a Surtitle model and its Rust tests, or verify each part in Linux CI."""

import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]
TLA_SHA256 = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
MODELS = {
    "ai-dispatch-ledger": ("AiDispatchLedger", "AiDispatchLedger_chart", "AiDispatchLedger_multi"),
    "transcript-retirement": ("TranscriptRetirement",),
}
# A group can still pass after its regression test disappears or becomes ignored.
LEDGER_TESTS = {
    "ledger_model_references_rust_functions",
    "ledger::tests::unknown_dispatch_blocks_an_already_approved_job_until_review",
    "ledger::tests::unknown_dispatch_blocks_other_jobs_until_acknowledged_even_after_restart",
    "vertex::fault_tests::model_boundary_replay::"
    "renewed_approval_fences_old_worker_completion_before_evidence_or_settlement",
}
RETIREMENT_TESTS = {
    "application::transcript::automatic::tests::"
    "retirement_preserves_review_input_across_cleanup_failures",
    "application::transcript::automatic::tests::"
    "retired_result_finishes_cleanup_after_restart_and_preserves_editable_local_content",
}


def mise_path(tool, relative, instructions):
    if shutil.which("mise"):
        env = dict(os.environ, MISE_OFFLINE="1")
        if os.name == "nt":
            # Sandboxed Windows shells can redirect LOCALAPPDATA.
            env.setdefault("MISE_DATA_DIR", str(Path.home() / "AppData/Local/mise"))
        result = subprocess.run(
            ["mise", "where", tool], env=env, capture_output=True, text=True
        )
        if result.returncode == 0:
            return Path(result.stdout.strip()) / relative
    raise SystemExit(instructions)


def check_models(areas):
    tools = os.environ.get("TLA2TOOLS") or mise_path(
        "http:tla2tools@1.7.4", "tla2tools.jar", "Set TLA2TOOLS to tla2tools.jar v1.7.4."
    )
    jar = Path(tools).resolve()
    if hashlib.sha256(jar.read_bytes()).hexdigest() != TLA_SHA256:
        raise SystemExit(f"{jar}: SHA-256 mismatch. Expected tla2tools.jar v1.7.4 ({TLA_SHA256}).")
    java = (
        os.environ.get("JAVA")
        or shutil.which("java")
        or mise_path("java", "bin/java", "Set JAVA to the Java executable or add it to PATH.")
    )
    for area in areas:
        spec = ROOT / ".agents/skills" / area / "spec"
        module = MODELS[area][0] + ".tla"
        for config in MODELS[area]:
            print(f"Checking {area}/{config}.cfg", flush=True)
            # TLC can write traces next to the module, even with -metadir.
            with tempfile.TemporaryDirectory() as temp:
                shutil.copyfile(spec / module, Path(temp) / module)
                shutil.copyfile(spec / f"{config}.cfg", Path(temp) / f"{config}.cfg")
                jvm = [java, "-XX:+UseParallelGC", "-Xmx512m", f"-Djava.io.tmpdir={temp}"]
                tlc = ["-jar", jar, "-workers", "1", "-config", f"{config}.cfg", module]
                subprocess.run(jvm + tlc, cwd=temp, check=True)


def rust_tests(*args, filters=()):
    command = [
        "cargo", "test", "--locked", "-p", *args,
        "--", "--format", "pretty", "--color", "never", *filters,
    ]
    print(" ".join(command), flush=True)
    result = subprocess.run(
        command, cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8", errors="replace"
    )
    print(result.stdout.rstrip(), flush=True)
    result.check_returncode()
    return set(re.findall(r"^test (\S+) \.\.\. ok$", result.stdout, re.MULTILINE))


def require_passed(expected, passed):
    missing = expected - passed
    if missing:
        raise SystemExit("Required Rust tests did not pass:\n" + "\n".join(sorted(missing)))


def check_ci_results():
    report = ElementTree.parse(ROOT / "work/test-results/nextest/ci/junit.xml")
    passed = {
        case.attrib["name"]
        for case in report.iter("testcase")
        if case.find("skipped") is None
        and case.find("failure") is None
        and case.find("error") is None
    }
    require_passed(LEDGER_TESTS | RETIREMENT_TESTS, passed)
    print("Required ledger and retirement tests passed in the workspace run.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("area", choices=[*MODELS, "models", "ci-results"])
    area = parser.parse_args().area
    if area == "ci-results":
        check_ci_results()
        return
    check_models(MODELS if area == "models" else [area])
    if area == "ai-dispatch-ledger":
        passed = rust_tests("surtitle-ai", "--test", "ledger_spec")
        passed |= rust_tests("surtitle-ai", "--lib", filters=("ledger::", "model_boundary_replay"))
        require_passed(LEDGER_TESTS, passed)
    elif area == "transcript-retirement":
        passed = rust_tests(
            "surtitle", "--lib", "--features", "e2e-test",
            filters=["--exact", *sorted(RETIREMENT_TESTS)],
        )
        require_passed(RETIREMENT_TESTS, passed)


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError, ElementTree.ParseError) as error:
        raise SystemExit(str(error)) from error
