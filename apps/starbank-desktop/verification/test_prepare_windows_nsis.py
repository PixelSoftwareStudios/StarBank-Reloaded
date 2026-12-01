"""Portable controls for the NSIS bootstrap. All archive and DLL bytes are synthetic."""

from dataclasses import replace
from hashlib import sha1, sha256
from io import BytesIO
from pathlib import Path
import stat
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

import prepare_windows_nsis as nsis


EXE = b"synthetic compiler GUI fixture"
DLL = b"synthetic utility DLL fixture"


def zip_fixture(*, extras=(), omit=None, exe=EXE):
    buffer = BytesIO()
    with ZipFile(buffer, "w", compression=ZIP_DEFLATED) as archive:
        for name in nsis.REQUIRED_FILES:
            if name not in (omit, nsis.UTILITY_PATH):
                payload = exe if name == "NSIS.exe" else name.encode()
                archive.writestr(f"{nsis.ZIP_ROOT}/{name}", payload)
        for entry, payload in extras:
            archive.writestr(entry, payload)
    return buffer.getvalue()


def fixture_pin(pin, data):
    return replace(pin, sha1=sha1(data).hexdigest(), sha256=sha256(data).hexdigest())


class PrepareNsis(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.workspace = Path(temporary.name).resolve()
        self.tools = self.workspace / "target" / ".tauri"
        self.cache = self.tools / "NSIS"
        self.messages = []

    def prepare(self, archive, *, fetch=None, zip_pin=None, utility_pin=None):
        if fetch is None:
            def fetch(asset):
                return archive if asset.name == nsis.NSIS.name else DLL
        return nsis.prepare(
            self.workspace,
            fetch=fetch,
            report=self.messages.append,
            nsis=zip_pin or fixture_pin(nsis.NSIS, archive),
            utility=utility_pin or fixture_pin(nsis.UTILITIES, DLL),
            exe_sha1=sha1(EXE).hexdigest(),
        )

    def test_verified_toolset_is_published_once(self):
        self.tools.mkdir(parents=True)
        sibling = self.tools / "other-tools"
        sibling.write_bytes(b"unrelated cache")
        self.assertEqual(self.prepare(zip_fixture()), self.cache)
        self.assertEqual((self.cache / "NSIS.exe").read_bytes(), EXE)
        self.assertEqual((self.cache / "Bin" / "makensis.exe").read_bytes(), b"Bin/makensis.exe")
        self.assertEqual((self.cache / nsis.UTILITY_PATH).read_bytes(), DLL)
        self.assertEqual(sibling.read_bytes(), b"unrelated cache")
        self.assertEqual({entry.name for entry in self.tools.iterdir()}, {"NSIS", "other-tools"})

    def test_a_transient_wrong_body_is_retried_without_leaking_it(self):
        archive = zip_fixture()
        sensitive = b"signed URL and other remote data"
        names = []

        def fetch(asset):
            names.append(asset.name)
            if len(names) == 1:
                return sensitive
            return archive if asset.name == nsis.NSIS.name else DLL

        self.assertEqual(self.prepare(archive, fetch=fetch), self.cache)
        self.assertEqual(names, [nsis.NSIS.name, nsis.NSIS.name, nsis.UTILITIES.name])
        self.assertIn("checksum mismatch", self.messages[0])
        self.assertIn(sha256(sensitive).hexdigest(), self.messages[0])
        self.assertNotIn(sensitive.decode(), "\n".join(self.messages))

    def test_each_published_digest_is_required_before_extraction(self):
        archive = zip_fixture()
        fixture = fixture_pin(nsis.NSIS, archive)
        for field in ("sha1", "sha256"):
            with self.subTest(field=field):
                calls = []

                def fetch(asset):
                    calls.append(asset.name)
                    return archive

                wrong = replace(fixture, **{field: "0" * len(getattr(fixture, field))})
                with patch.object(nsis, "extract_verified") as extract:
                    with self.assertRaisesRegex(nsis.BootstrapError, "after 3 attempts"):
                        self.prepare(archive, fetch=fetch, zip_pin=wrong)
                self.assertEqual(calls, [nsis.NSIS.name] * 3)
                extract.assert_not_called()
                self.assertFalse(self.tools.exists())

    def test_wrong_dll_never_populates_the_cache(self):
        archive = zip_fixture()
        with patch.object(nsis, "extract_verified") as extract:
            with self.assertRaisesRegex(nsis.BootstrapError, "utilities .* after 3 attempts"):
                self.prepare(archive, utility_pin=fixture_pin(nsis.UTILITIES, b"different DLL"))
        extract.assert_not_called()
        self.assertFalse(self.tools.exists())

    def test_invalid_toolset_leaves_no_published_or_temporary_tree(self):
        for archive, diagnostic in (
            (zip_fixture(omit="Include/MUI2.nsh"), "missing required file Include/MUI2.nsh"),
            (zip_fixture(exe=b"different NSIS"), "NSIS.exe SHA-1 mismatch"),
        ):
            with self.subTest(diagnostic=diagnostic):
                with self.assertRaisesRegex(nsis.BootstrapError, diagnostic):
                    self.prepare(archive)
                self.assertEqual(list(self.tools.iterdir()), [])

    def test_unexpected_archive_paths_are_refused_even_with_matching_hashes(self):
        for path in ("other/file", "nsis-3.13/../outside", "nsis-3.13/CON.txt",
                     "nsis-3.13/alternate:stream", r"nsis-3.13\alternate"):
            with self.subTest(path=path):
                with self.assertRaisesRegex(nsis.BootstrapError, "published root|unsafe Windows"):
                    self.prepare(zip_fixture(extras=[(path, b"payload")]))
                self.assertEqual(list(self.tools.iterdir()), [])
                self.assertFalse((self.workspace / "outside").exists())

    def test_symlink_and_case_collision_are_refused(self):
        symlink = ZipInfo("nsis-3.13/link")
        symlink.create_system = 3
        symlink.external_attr = (stat.S_IFLNK | 0o777) << 16
        for entry, diagnostic in ((symlink, "contains a link"),
                                  ("nsis-3.13/include/additional", "case-colliding")):
            with self.subTest(diagnostic=diagnostic):
                with self.assertRaisesRegex(nsis.BootstrapError, diagnostic):
                    self.prepare(zip_fixture(extras=[(entry, b"synthetic")]))
                self.assertEqual(list(self.tools.iterdir()), [])

    def test_compressed_archive_cannot_expand_past_the_total_limit(self):
        oversized = zip_fixture(extras=[("nsis-3.13/large", bytes(1024))])
        with patch.object(nsis, "MAX_UNPACKED_BYTES", 512):
            with self.assertRaisesRegex(nsis.BootstrapError, "expansion exceeds"):
                self.prepare(oversized)
        self.assertEqual(list(self.tools.iterdir()), [])

    def test_an_existing_unknown_cache_is_refused_before_fetch(self):
        self.cache.mkdir(parents=True)
        sentinel = self.cache / "sentinel"
        sentinel.write_bytes(b"do not replace")
        with self.assertRaisesRegex(nsis.BootstrapError, "already exists"):
            self.prepare(zip_fixture(), fetch=lambda _: self.fail("fetched despite cache"))
        self.assertEqual(sentinel.read_bytes(), b"do not replace")
        self.assertEqual(list(self.cache.iterdir()), [sentinel])

    def test_invalid_cache_ancestor_is_refused_before_fetch(self):
        self.tools.parent.mkdir()
        self.tools.write_bytes(b"foreign object")
        with self.assertRaisesRegex(nsis.BootstrapError, "not an ordinary directory"):
            self.prepare(zip_fixture(), fetch=lambda _: self.fail("fetched despite bad parent"))
        self.assertEqual(self.tools.read_bytes(), b"foreign object")


if __name__ == "__main__":
    unittest.main()
