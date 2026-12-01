"""Synthetic tests for exact artifacts and import controls."""

import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from verify_imports import (
    CRATE, INTEGRATION, MANIFEST, check_import_tables, import_table, select_artifact,
)


SOURCE = CRATE / "tests" / f"{INTEGRATION}.rs"
EXE = CRATE / "target" / f"{INTEGRATION}-synthetic.exe"
NORMAL = """Dump of file synthetic.exe

File Type: EXECUTABLE IMAGE

  Section contains the following imports:

    KERNEL32.dll
                 12A LoadLibraryExW
                 341 GetProcAddress
"""
DELAY = """  Section contains the following delay load imports:

    KERNEL32.dll
    0000000000143E84 23 CreateFileTransactedW
"""
STATIC_CONTROL = NORMAL + """
                 A0F CreateFileTransactedW

    KTMw32.dll
                  14 CreateTransaction
                  20 CommitTransaction
                  66 RollbackTransaction
"""
FOOTER = "\n  Summary\n\n        4000 .data\n"


def artifact() -> dict:
    return {
        "reason": "compiler-artifact",
        "manifest_path": str(MANIFEST),
        "target": {"kind": ["test"], "name": INTEGRATION, "src_path": str(SOURCE)},
        "profile": {"test": True},
        "executable": str(EXE),
    }


class ArtifactTests(unittest.TestCase):
    def test_paths_come_from_the_actual_owning_crate(self) -> None:
        self.assertEqual(CRATE.name, "starbank-fs")
        self.assertIn('name = "starbank-fs"', MANIFEST.read_text(encoding="utf-8"))
        self.assertTrue(SOURCE.is_file())
        self.assertTrue((CRATE / "src" / "lib.rs").is_file())

    def test_selects_exact_manifest_and_target(self) -> None:
        other = artifact()
        other["manifest_path"] = str(CRATE / "other" / "Cargo.toml")
        dependency = artifact()
        dependency["profile"]["test"] = False
        unit = artifact()
        unit["target"]["kind"] = ["lib"]
        wrong_source = artifact()
        wrong_source["target"]["src_path"] = str(CRATE / "tests" / "different.rs")
        output = "\n".join(
            json.dumps(entry) for entry in [other, dependency, unit, wrong_source, artifact()]
        )
        self.assertEqual(select_artifact(output, "test", INTEGRATION, SOURCE), EXE)

    def test_refuses_missing_ambiguous_or_nonabsolute_artifact(self) -> None:
        with self.assertRaisesRegex(ValueError, "got 0"):
            select_artifact("", "test", INTEGRATION, SOURCE)
        with self.assertRaisesRegex(ValueError, "got 2"):
            select_artifact("\n".join([json.dumps(artifact())] * 2), "test", INTEGRATION, SOURCE)
        relative = artifact()
        relative["executable"] = EXE.name
        with self.assertRaisesRegex(ValueError, "invalid executable"):
            select_artifact(json.dumps(relative), "test", INTEGRATION, SOURCE)


class ImportTests(unittest.TestCase):
    def test_accepts_dynamic_and_static_control(self) -> None:
        dynamic = NORMAL.replace("synthetic.exe", "KtmW32.dll") + FOOTER
        check_import_tables(dynamic, STATIC_CONTROL + FOOTER)

    def test_rejects_normal_or_delay_loaded_symbols(self) -> None:
        for addition in ["    KtmW32.dll\n", "                 12F CreateTransaction\n", DELAY]:
            with self.subTest(addition=addition), self.assertRaisesRegex(
                ValueError, "static or delay-loaded"
            ):
                check_import_tables(NORMAL + addition + FOOTER, STATIC_CONTROL + FOOTER)

    def test_rejects_missing_control_and_incomplete_or_failed_output(self) -> None:
        with self.assertRaisesRegex(ValueError, "positive control.*RollbackTransaction"):
            check_import_tables(
                NORMAL + FOOTER, STATIC_CONTROL.replace("RollbackTransaction", "Other") + FOOTER
            )
        with self.assertRaisesRegex(ValueError, "DUMPBIN summary"):
            check_import_tables(NORMAL, STATIC_CONTROL + FOOTER)
        with self.assertRaisesRegex(ValueError, "executable image"):
            check_import_tables(
                NORMAL.replace("EXECUTABLE IMAGE", "DLL") + FOOTER, STATIC_CONTROL + FOOTER
            )
        with self.assertRaisesRegex(ValueError, "inspection error"):
            check_import_tables(NORMAL + "warning LNK4048: failure" + FOOTER, STATIC_CONTROL + FOOTER)

    def test_tool_failure_cannot_supply_apparently_valid_table(self) -> None:
        for status, stderr in [(1, ""), (0, "tool error")]:
            failure = subprocess.CompletedProcess(
                args=[], returncode=status, stdout=NORMAL + FOOTER, stderr=stderr
            )
            with patch("verify_imports.subprocess.run", return_value=failure):
                with self.assertRaisesRegex(ValueError, "DUMPBIN failed"):
                    import_table(Path("dumpbin.exe"), EXE)


if __name__ == "__main__":
    unittest.main()
