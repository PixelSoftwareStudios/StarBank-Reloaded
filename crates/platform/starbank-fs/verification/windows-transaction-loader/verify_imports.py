"""Inspect the two exact Windows test artifacts and run the inspected gateway."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys


CRATE = Path(__file__).resolve().parents[2]
MANIFEST = CRATE / "Cargo.toml"
FIXTURE = "local_ntfs_dynamic_transaction_exports_preserve_untouched_fixture"
INTEGRATION = "windows_transaction_loader"
STATIC_IMPORTS = (
    "ktmw32.dll",
    "CreateTransaction",
    "CommitTransaction",
    "RollbackTransaction",
    "CreateFileTransactedW",
)
NORMAL_HEADER = "section contains the following imports:"
DELAY_HEADER = "section contains the following delay load imports:"
RUNTIME_IMPORTS = ("LoadLibraryExW", "GetProcAddress")
EXECUTABLE_HEADER = "file type: executable image"
DUMPER_VERSION = re.compile(
    r"^Microsoft \(R\) COFF/PE Dumper Version ([\d.]+)$", re.MULTILINE
)


def build_test(selector: list[str], kind: str, name: str, source: Path) -> Path:
    build = subprocess.run(
        [
            "cargo",
            "test",
            "--locked",
            "--offline",
            "--manifest-path",
            str(MANIFEST),
            "--no-run",
            "--message-format=json",
            *selector,
        ],
        cwd=CRATE,
        stdout=subprocess.PIPE,
        encoding="utf-8",
        check=False,
    )
    if build.returncode != 0:
        print(build.stdout, file=sys.stderr, end="")
        build.check_returncode()
    executable = select_artifact(build.stdout, kind, name, source)
    if not executable.is_file():
        raise ValueError(f"executable artifact for {name} is missing: {executable}")
    return executable


def select_artifact(output: str, kind: str, name: str, source: Path) -> Path:
    matches = []
    for line in output.splitlines():
        record = json.loads(line)
        if record["reason"] != "compiler-artifact":
            continue
        target = record["target"]
        if (
            Path(record["manifest_path"]) == MANIFEST
            and target["kind"] == [kind]
            and target["name"] == name
            and Path(target["src_path"]) == source
            and record["profile"]["test"] is True
            and record["executable"] is not None
        ):
            matches.append(Path(record["executable"]))
    if len(matches) != 1:
        raise ValueError(f"expected one executable artifact for {name}, got {len(matches)}")
    executable = matches[0]
    if not executable.is_absolute() or executable.suffix.lower() != ".exe":
        raise ValueError(f"invalid executable artifact for {name}: {executable}")
    return executable


def import_table(dumpbin: Path, executable: Path) -> str:
    result = subprocess.run(
        [str(dumpbin), "/IMPORTS", str(executable)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        encoding="utf-8",
        errors="replace",
        env=dict(os.environ, VSLANG="1033"),
        timeout=30,
        check=False,
    )
    if result.returncode != 0 or result.stderr.strip():
        raise ValueError(
            f"DUMPBIN failed for {executable} (exit {result.returncode}): "
            f"{result.stderr.strip() or result.stdout.strip()}"
        )
    return result.stdout


def contains_name(output: str, name: str) -> bool:
    return re.search(rf"(?<![\w.]){re.escape(name)}(?![\w.])", output, re.IGNORECASE) is not None


def import_sections(output: str) -> str:
    if re.search(r"\b(?:fatal error|warning) LNK\d+\b", output, re.IGNORECASE):
        raise ValueError("DUMPBIN reported an import inspection error or warning")
    lines = output.splitlines()
    headers = [line.strip().casefold() for line in lines]
    if headers.count(EXECUTABLE_HEADER) != 1:
        raise ValueError("DUMPBIN did not identify exactly one executable image")
    if headers.count(NORMAL_HEADER) != 1 or headers.count(DELAY_HEADER) > 1:
        raise ValueError("unexpected DUMPBIN import section headings")
    if headers.count("summary") != 1:
        raise ValueError("missing or repeated DUMPBIN summary")
    start = headers.index(NORMAL_HEADER)
    end = headers.index("summary")
    if (
        headers.index(EXECUTABLE_HEADER) >= start
        or end <= start
        or DELAY_HEADER in headers[:start]
        or DELAY_HEADER in headers[end:]
    ):
        raise ValueError("unexpected DUMPBIN import section order")
    return "\n".join(lines[start + 1 : end])


def check_import_tables(dynamic_table: str, static_table: str) -> None:
    dynamic_names = import_sections(dynamic_table)
    static_names = import_sections(static_table)
    if not all(contains_name(dynamic_names, name) for name in RUNTIME_IMPORTS):
        raise ValueError("the gateway fixture is missing its expected runtime loader imports")
    unexpected = [name for name in STATIC_IMPORTS if contains_name(dynamic_names, name)]
    if unexpected:
        raise ValueError(f"gateway has static or delay-loaded TxF imports: {unexpected}")
    missing = [name for name in STATIC_IMPORTS if not contains_name(static_names, name)]
    if missing:
        raise ValueError(f"the unit-test positive control is missing expected imports: {missing}")


def sha256(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_digest(path: Path, expected: str) -> None:
    if sha256(path) != expected:
        raise ValueError(f"inspected file changed: {path}")


def main() -> None:
    if sys.platform != "win32" or len(sys.argv) != 2:
        raise ValueError("usage on native Windows: verify_imports.py <absolute path to dumpbin.exe>")
    dumpbin = Path(sys.argv[1])
    if not dumpbin.is_absolute() or dumpbin.name.lower() != "dumpbin.exe" or not dumpbin.is_file():
        raise ValueError("supply the absolute path to Visual Studio dumpbin.exe")
    integration = build_test(
        ["--test", INTEGRATION], "test", INTEGRATION, CRATE / "tests" / f"{INTEGRATION}.rs"
    )
    static = build_test(["--lib"], "lib", "starbank_fs", CRATE / "src" / "lib.rs")
    digests = {path: sha256(path) for path in (dumpbin, integration, static)}
    dynamic_table = import_table(dumpbin, integration)
    static_table = import_table(dumpbin, static)
    versions = [DUMPER_VERSION.findall(table) for table in (dynamic_table, static_table)]
    if len(versions[0]) != 1 or versions[0] != versions[1]:
        raise ValueError("missing or inconsistent DUMPBIN version")
    check_import_tables(dynamic_table, static_table)
    for path, digest in digests.items():
        verify_digest(path, digest)
    print(f"DUMPBIN version {versions[0][0]}", flush=True)
    for path, digest in digests.items():
        print(f"{digest}  {path}", flush=True)
    print("DUMPBIN verified dynamic gateway and static unit-test control imports", flush=True)
    subprocess.run([str(integration)], timeout=30, check=True)
    selected = subprocess.run(
        [str(integration), "--list", "--ignored", "--exact", FIXTURE],
        stdout=subprocess.PIPE,
        text=True,
        timeout=10,
        check=True,
    )
    if selected.stdout.splitlines().count(f"{FIXTURE}: test") != 1:
        raise ValueError("expected exactly one native fixture in inspected executable")
    verify_digest(integration, digests[integration])
    subprocess.run(
        [str(integration), "--ignored", "--exact", FIXTURE, "--nocapture"],
        timeout=45,
        check=True,
    )
    verify_digest(integration, digests[integration])


if __name__ == "__main__":
    main()
