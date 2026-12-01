"""Prepare the pinned Tauri 2.12.6 NSIS cache on a fresh hosted Windows runner."""

from dataclasses import dataclass
from hashlib import sha1, sha256
from http.client import HTTPException
from io import BytesIO
import os
from pathlib import Path
import stat
import sys
from tempfile import TemporaryDirectory
from time import monotonic
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener
from zipfile import BadZipFile, ZipFile


ATTEMPTS = 3
REQUEST_SECONDS = 20
CHUNK_BYTES = 64 * 1024
ZIP_ROOT = "nsis-3.13"
MAX_ENTRIES = 10_000
MAX_ENTRY_CHARS = 512
MAX_ENTRY_PARTS = 20
MAX_FILE_BYTES = 16 * 1024 * 1024
MAX_UNPACKED_BYTES = 128 * 1024 * 1024
UTILITY_PATH = "Plugins/x86-unicode/additional/nsis_tauri_utils.dll"
EXE_SHA1 = "6d45d4e8ccf18fe1fdac9164058f356102a2ecf2"
# Same required paths as tauri-bundler 2.10.6's Windows NSIS cache gate.
REQUIRED_FILES = (
    "NSIS.exe",
    "makensis.exe",
    "Bin/makensis.exe",
    "Stubs/lzma-x86-unicode",
    "Stubs/lzma_solid-x86-unicode",
    UTILITY_PATH,
    "Include/MUI2.nsh",
    "Include/FileFunc.nsh",
    "Include/x64.nsh",
    "Include/nsDialogs.nsh",
    "Include/WinMessages.nsh",
    "Include/Win/COM.nsh",
    "Include/Win/Propkey.nsh",
    "Include/Win/RestartManager.nsh",
)
DEVICE_NAMES = {
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$",
    *(f"{prefix}{n}" for prefix in ("COM", "LPT") for n in "123456789¹²³"),
}


@dataclass(frozen=True)
class Asset:
    name: str
    url: str
    sha1: str
    sha256: str
    max_bytes: int


NSIS = Asset(
    "NSIS 3.13 ZIP",
    "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip",
    "db14f8af2ea346b786c6ae19343f61aaf5e09b8e",
    "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8",
    3 * 1024 * 1024,
)
UTILITIES = Asset(
    "NSIS Tauri utilities 0.5.3 DLL",
    "https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.5.3/nsis_tauri_utils.dll",
    "75197fee3c6a814fe035788d1c34ead39349b860",
    "5ba143b5db4a87d32d6e7802e033330aae56cbceabe0d1e3ba41948385ad4709",
    1024 * 1024,
)


class BootstrapError(Exception):
    """Failure messages may be emitted to CI without exposing response data."""


class ReleaseRedirect(HTTPRedirectHandler):
    max_redirections = 3
    max_repeats = 1

    def redirect_request(self, req, fp, code, message, headers, newurl):
        try:
            target = urlsplit(newurl)
            accepted = (
                target.scheme == "https"
                and target.hostname in {"github.com", "release-assets.githubusercontent.com"}
                and target.port in {None, 443}
                and target.username is None
                and target.password is None
            )
        except ValueError:
            accepted = False
        if not accepted:
            raise BootstrapError("release redirect target was refused")
        return super().redirect_request(req, fp, code, message, headers, newurl)


def fetch_release(asset):
    opener = build_opener(ReleaseRedirect())
    request = Request(asset.url, headers={"User-Agent": "StarBank-NSIS-CI"})
    deadline = monotonic() + REQUEST_SECONDS
    with opener.open(request, timeout=REQUEST_SECONDS) as response:
        if response.status != 200:
            raise BootstrapError(f"HTTP {response.status} was refused")
        reported = response.headers.get("Content-Length")
        if reported is not None and (
            not reported.isascii() or not reported.isdecimal()
            or len(reported) > len(str(asset.max_bytes))
            or not 0 < int(reported) <= asset.max_bytes
        ):
            raise BootstrapError("HTTP 200 Content-Length exceeds permitted bounds")
        body = bytearray()
        while True:
            if monotonic() >= deadline:
                raise BootstrapError(f"HTTP 200 body deadline exceeded after {len(body)} bytes")
            chunk = response.read1(min(CHUNK_BYTES, asset.max_bytes + 1 - len(body)))
            if not chunk:
                break
            body.extend(chunk)
            if len(body) > asset.max_bytes:
                raise BootstrapError(f"HTTP 200 body exceeded the {asset.max_bytes}-byte bound")
        if reported is not None and len(body) != int(reported):
            raise BootstrapError(f"HTTP 200 body ended at {len(body)} of {int(reported)} bytes")
        return bytes(body)


def verified_bytes(asset, fetch, report):
    for attempt in range(1, ATTEMPTS + 1):
        prefix = f"{asset.name}, attempt {attempt}/{ATTEMPTS}"
        try:
            body = fetch(asset)
        except HTTPError as error:
            report(f"{prefix}: HTTP {error.code} refused.")
            error.close()
            continue
        except BootstrapError as error:
            report(f"{prefix}: {error}.")
            continue
        except (OSError, HTTPException):
            report(f"{prefix}: HTTPS request or response read failed.")
            continue
        if not 0 < len(body) <= asset.max_bytes:
            report(f"{prefix}: received {len(body)} bytes outside the permitted bounds.")
            continue
        actual_sha1 = sha1(body).hexdigest()
        actual_sha256 = sha256(body).hexdigest()
        if actual_sha1 == asset.sha1 and actual_sha256 == asset.sha256:
            report(f"{prefix}: verified {len(body)} bytes with both pinned checksums.")
            return body
        report(
            f"{prefix}: checksum mismatch after {len(body)} bytes. "
            f"SHA-1 expected {asset.sha1}, got {actual_sha1}. "
            f"SHA-256 expected {asset.sha256}, got {actual_sha256}."
        )
    raise BootstrapError(f"no verified download for {asset.name} after {ATTEMPTS} attempts")


def archive_entries(archive):
    members = archive.infolist()
    if not 0 < len(members) <= MAX_ENTRIES:
        raise BootstrapError("NSIS ZIP entry count exceeds the permitted bounds")
    entries = {}
    spelling = {}
    total = 0
    for info in members:
        name = info.orig_filename
        directory = name.endswith("/")
        parts = tuple(name.removesuffix("/").split("/"))
        if len(name) > MAX_ENTRY_CHARS or len(parts) > MAX_ENTRY_PARTS:
            raise BootstrapError("NSIS ZIP entry path exceeds the permitted bounds")
        if parts[0] != ZIP_ROOT or (len(parts) == 1 and not directory):
            raise BootstrapError("NSIS ZIP entry lies outside the published root")
        for part in parts:
            if (not part or part.endswith((".", " "))
                or any(ord(char) < 32 or char in '<>:"\\|?*' for char in part)
                or part.split(".", 1)[0].rstrip(" ").upper() in DEVICE_NAMES):
                raise BootstrapError("NSIS ZIP contains an unsafe Windows entry name")
        kind = stat.S_IFMT(info.external_attr >> 16)
        if (
            kind not in (0, stat.S_IFDIR if directory else stat.S_IFREG)
            or info.external_attr & stat.FILE_ATTRIBUTE_REPARSE_POINT
            or info.flag_bits & 1  # ZIP encryption flag
        ):
            raise BootstrapError("NSIS ZIP contains a link or unsupported entry")
        total += info.file_size
        if (
            not 0 <= info.file_size <= MAX_FILE_BYTES
            or (directory and info.file_size != 0)
            or total > MAX_UNPACKED_BYTES
        ):
            raise BootstrapError("NSIS ZIP expansion exceeds the permitted bounds")
        for end in range(1, len(parts) + 1):
            prefix = parts[:end]
            folded = tuple(part.casefold() for part in prefix)
            if spelling.setdefault(folded, prefix) != prefix:
                raise BootstrapError("NSIS ZIP contains case-colliding entries")
        if parts in entries:
            raise BootstrapError("NSIS ZIP contains duplicate entries")
        entries[parts] = (info, directory)
    for parts in entries:
        for end in range(1, len(parts)):
            parent = entries.get(parts[:end])
            if parent is not None and not parent[1]:
                raise BootstrapError("NSIS ZIP aliases a file as a directory")
    return entries


def extract_verified(archive_bytes, scratch):
    with ZipFile(BytesIO(archive_bytes)) as archive:
        for parts, (info, directory) in archive_entries(archive).items():
            destination = scratch.joinpath(*parts)
            if directory:
                destination.mkdir(parents=True, exist_ok=True)
                continue
            destination.parent.mkdir(parents=True, exist_ok=True)
            written = 0
            with archive.open(info) as source, destination.open("xb") as output:
                while chunk := source.read(CHUNK_BYTES):
                    written += len(chunk)
                    if written > info.file_size:
                        raise BootstrapError("NSIS ZIP expanded beyond its declared file length")
                    output.write(chunk)
            if written != info.file_size:
                raise BootstrapError("NSIS ZIP ended before its declared file length")
    return scratch / ZIP_ROOT


def lstat_optional(path):
    try:
        return path.lstat()
    except FileNotFoundError:
        return None


def require_directory(path, *, optional=False):
    entry = lstat_optional(path)
    if entry is None and optional:
        return
    if (
        entry is None
        or not stat.S_ISDIR(entry.st_mode)
        or getattr(entry, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    ):
        raise BootstrapError("NSIS workspace or cache ancestor is not an ordinary directory")


def fresh_cache(workspace):
    if not workspace.is_absolute() or ".." in workspace.parts:
        raise BootstrapError("NSIS workspace must be an absolute ordinary path")
    for directory in (*reversed(workspace.parents), workspace):
        require_directory(directory)
    target = workspace / "target"
    tools = target / ".tauri"
    require_directory(target, optional=True)
    require_directory(tools, optional=True)
    cache = tools / "NSIS"
    if lstat_optional(cache) is not None:
        raise BootstrapError("NSIS cache already exists; preserving it")
    return cache


def prepare(workspace, *, fetch=fetch_release, report=print, nsis=NSIS,
            utility=UTILITIES, exe_sha1=EXE_SHA1):
    cache = fresh_cache(workspace)
    archive = verified_bytes(nsis, fetch, report)
    dll = verified_bytes(utility, fetch, report)
    fresh_cache(workspace)
    cache.parent.mkdir(parents=True, exist_ok=True)
    fresh_cache(workspace)
    with TemporaryDirectory(prefix=".nsis-stage-", dir=cache.parent) as temp:
        toolset = extract_verified(archive, Path(temp))
        plugin = toolset / UTILITY_PATH
        plugin.parent.mkdir(parents=True, exist_ok=True)
        with plugin.open("xb") as output:
            output.write(dll)
        for name in REQUIRED_FILES:
            if not (toolset / name).is_file():
                raise BootstrapError(f"verified NSIS toolset is missing required file {name}")
        actual = sha1((toolset / "NSIS.exe").read_bytes()).hexdigest()
        if actual != exe_sha1:
            raise BootstrapError(f"NSIS.exe SHA-1 mismatch: expected {exe_sha1}, got {actual}")
        fresh_cache(workspace)
        # This is a same-volume rename. On Windows os.rename fails if the target
        # appears after the check, even if the target is an empty directory.
        toolset.rename(cache)
    report("Verified NSIS toolset published to target/.tauri/NSIS.")
    return cache


def hosted_workspace():
    if sys.platform != "win32" or any(
        os.environ.get(name) != value for name, value in {
            "GITHUB_ACTIONS": "true",
            "RUNNER_ENVIRONMENT": "github-hosted",
            "RUNNER_OS": "Windows",
            "RUNNER_ARCH": "X64",
        }.items()
    ):
        raise BootstrapError("expected a fresh GitHub-hosted Windows x64 job")
    workspace = Path(os.environ.get("GITHUB_WORKSPACE", ""))
    if (
        not workspace.is_absolute()
        or len(workspace.drive) != 2
        or not workspace.drive.endswith(":")
        or workspace != Path(__file__).absolute().parents[3]
    ):
        raise BootstrapError("NSIS script must run from the checked-out workspace")
    for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"):
        value = os.environ.get(key)
        if value is not None and Path(value) != workspace / "target":
            raise BootstrapError(f"unexpected {key}; expected the workspace target directory")
    return workspace


def main():
    try:
        if len(sys.argv) != 1:
            raise BootstrapError("the NSIS bootstrap accepts no arguments")
        prepare(hosted_workspace())
    except BootstrapError as error:
        print(f"NSIS bootstrap failed: {error}", file=sys.stderr)
        return 1
    except (BadZipFile, OSError, RuntimeError, ValueError):
        print("NSIS bootstrap failed while reading or publishing the verified toolset.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
