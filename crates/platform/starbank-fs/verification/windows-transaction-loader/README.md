# Windows transaction loader qualification

This WP-07 / REQ-SAVE-02 fixture exercises optional TxF export loading in a separate Windows integration executable. The production Windows persistence gate stays unchanged.

Run on native Windows with a Visual Studio toolchain and a local NTFS temporary directory.

```powershell
python crates/platform/starbank-fs/verification/windows-transaction-loader/verify_imports.py $dumpbin
```

Pass the absolute path to Visual Studio's `dumpbin.exe`. The verifier selects both executables from locked Cargo artifact records. The integration target links the normal `starbank-fs` library. Its normal and delay import tables must have the system loader imports and exclude KtmW32 and all four TxF exports. The library unit-test executable provides the static positive control. The verifier runs the resolver tests and the exact NTFS case from the inspected integration executable. [Cargo integration targets](https://doc.rust-lang.org/cargo/reference/cargo-targets.html#integration-tests) · [DUMPBIN imports](https://learn.microsoft.com/en-us/cpp/build/reference/imports-dumpbin)

The gateway resolves `CreateTransaction`, `CommitTransaction`, and `RollbackTransaction` from KtmW32, and `CreateFileTransactedW` from Kernel32. It checks all exports before binding their pinned `windows-sys` 0.61.2 ABIs. Absolute paths come from `GetSystemDirectoryW`, and the gateway supplies `LOAD_LIBRARY_SEARCH_SYSTEM32` on each load. This assumes the controlled normal process loader configuration. DLL redirection and already-loaded module behavior remain governed by the process environment. [Windows loader contract](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw) · [Windows export lookup](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getprocaddress)

Injected resolver failures cover both modules and all four exports before pointer casting or calls. The native case uses the current caller token and an exclusively created synthetic file. It verifies NTFS, derives the volume GUID path from the held read bridge, and checks the writer's native file identity. The gateway lends a scoped read-only reference to observe the exact bounded bytes and retains ownership of the Windows file handle. It closes the writer before the callback's result reaches the fixture, which confirms rollback and requires a fresh snapshot to match the opening bytes and fingerprint. A separate empty transaction exercises commit. The only data write seeds the synthetic fixture.

Use `python3 -B crates/platform/starbank-fs/verification/windows-transaction-loader/test_verify_imports.py` to check synthetic artifact and import receipts on any development host. Native evidence applies to the inspected integration executable and temporary fixture. Reachable shipping imports, metadata isolation, native replacement, and durability require separate qualification.

Independent Rust ABI/lifetime and verifier/workflow reviews passed. The gateway owns each file inside scoped read access, so forgetting the borrowed reader cannot leak that file past the observation call. Deliberately forgetting a transaction remains a resource leak, not an export-pointer escape guarantee. The fixture closes its file before explicit rollback and preserves the observation result until rollback and fresh readback succeed.

Local Rust 1.100.0 locked/offline Windows all-target/all-feature check and strict Clippy, warnings-denied rustdoc, workspace formatting and the 421-file source gate passed with the integration target compiled. Seven synthetic Python receipt tests passed, as did workflow/documentation checks and eleven macOS filesystem tests (two internal workers ignored). No native Windows loader call or PE inspection ran locally. CI selects the existing Visual Studio installation's default x64 toolset and records DUMPBIN's actual version and hash. The proof step has a five-minute limit and runs independently of earlier native failures.

## Hosted Windows result

At `fa901f1`, the Windows 2025 x64 loader step passed with MSVC toolset `14.52.37025` and DUMPBIN `14.52.37029.0`. The inspected integration executable had the expected system loader imports and no normal or delay TxF imports. The separate unit-test executable contained the static KtmW32 import and all four TxF symbols. The same inspected integration executable passed all three ordinary resolver tests and the one exact ignored NTFS case. Under the runner's caller token, the native fixture confirmed rollback, matched the original bytes and fingerprint on fresh readback, and committed a separate empty transaction. [Passing loader step](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46744569478/job/142990600278#step:59:1)

| Inspected file | SHA-256 |
| --- | --- |
| DUMPBIN | `34f2e3490499f92ac68870f198464bc0dcd662dca095bc2c41f035b96da6d134` |
| Integration executable | `bf6e1d8523a5361cac4fc190240dae0e40ce8350cc74cee6841032ed759709e1` |
| Static unit-test executable | `2650fc959dac538a945dadaa6969f4c66bba944d62f8bab9be3aeb3360e6b60b` |

The earlier writer-only EA diagnostic failed in the same job. Loader absence was exercised through injected resolver failures. A host without the system exports and the import tables of shipping executables remain unqualified. Windows replacement stays disabled. [Writer-only EA diagnostic](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46744569478/job/142990600278#step:53:1)
