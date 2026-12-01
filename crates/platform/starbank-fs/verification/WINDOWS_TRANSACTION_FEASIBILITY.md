# Windows transactional write feasibility

WP-07 / REQ-SAVE-02 and REQ-BACKUP-02. This is a test-only experiment. Windows production replacement and restore remain unavailable.

The next question is whether an existing unnamed stream can be updated transactionally while retaining the same file object, without copying security metadata onto a staged replacement. The acceptance case must prove actual reduced-token local NTFS behavior, not infer it from compilation or ordinary `ReplaceFileW` semantics. Microsoft documents isolated transactional writes and whole-file locking, but discourages depending on TxF and warns that power-fault integrity depends on storage/cache behavior. This experiment neither changes machine settings nor enables token privileges. [Isolation and locking](https://learn.microsoft.com/en-us/windows/win32/fileio/txf-basic-concepts) · [API availability warning](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createfiletransactedw) · [Power-fault limits](https://learn.microsoft.com/en-us/windows/win32/fileio/deploying-transactional-ntfs)

## Plan and acceptance

The initial ignored `windows::transaction_qualification::local_ntfs_transactional_write_handoff` experiment used three owned temporary fixtures under the existing verified reduced token. Each bank has a Unicode name, hidden attribute and independently seeded named stream. The transaction, bridge and writer use noninheritable owned handles; the final held name is resolved to a bounded native UTF-16 volume-GUID path. Opening the transactional writer must match the held parent, terminal name, file identity, complete observation and digest before any mutation.

- Commit: prove the ordinary bridge denies leaf rename, write different-length bytes and set EOF inside the transaction, observe new bytes inside and old bytes outside, close the transactional writer, acquire the strict ordinary reader before commit, then verify exact new bytes through that reader and a fresh independent read. Retain the original file/parent identities, known attributes, creation time and named-stream bytes.
- Rollback: write an invalid partial prefix inside the transaction, prove the ordinary view remains unchanged, close the writer and roll back. A fresh read must equal the complete opening fingerprint and bytes, with the sentinel stream retained.
- Stale input: change the file externally before the transaction, prove the transactional view actually sees the external version, reject the old expected fingerprint before writing, roll back and independently verify the external version survived unchanged.

The initial acceptance did not silently skip unavailable APIs, unsupported filesystems, sharing conflicts or failed assertions. The 15-second KTM timeout applies before transaction preparation and is not a commit deadline. The exact ignored case runs at the end of the Windows core CI job, after existing required qualification and documentation checks, using `--no-tests fail`.

## Executed local checks

On macOS arm64 with Rust 1.100.0 first on PATH, these commands passed with the existing pinned dependencies and installed MSVC target:

```sh
cargo check --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --all-targets
cargo clippy --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --no-deps
cargo fmt --all -- --check
```

## Native counterexample and rejection regression

At `bbcf6c7`, native Windows run `46571119686` failed the original positive experiment. The reduced effective token had no administrator membership. The transacted writer opened and matched the full expected fingerprint; the staged shorter bytes and EOF were visible inside, while the ordinary bridge still saw the old bytes. After the writer closed, opening the strict ordinary reader failed with `ERROR_SHARING_VIOLATION` (32) while the transaction was active. Commit was never reached. The experiment ended with zero passed and one failed selected test; the separate partial-rollback and stale-input fixtures were not reached. [Failed native experiment](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46571119686/job/142382245364)

The complete run finished fourteen successful jobs and this single failed experiment. All prior Windows history cases, the full browser matrix and both installed Linux jobs passed; those results do not qualify the failed write handoff.

This invalidates the proposed precommit handoff. Microsoft also documents that a transaction ending invalidates its transacted file handles; retaining the writer is not a documented postcommit-readback solution. [Handle lifetime](https://learn.microsoft.com/en-us/windows/win32/fileio/how-to-use-transactional-ntfs#key-points-of-the-txf-programming-model)

The replacement ignored regression is named `windows::transaction_qualification::local_ntfs_transactional_handoff_refusal_and_rollback`. It preserves every preceding identity, EOF and isolated-view assertion, requires the exact sharing error at the rejected handoff, explicitly rolls back, then independently verifies the complete opening fingerprint, bytes and sentinel stream. It also executes the existing partial-rollback and stale-input cases. This deliberately narrows the claim to observed refusal and safe rollback; it is not a successful commit qualification. Its native results are pending a fresh run.

At `019277b`, native Windows passed this exact regression under the verified reduced token, including explicit handoff rollback, the separate invalid-prefix rollback and stale-fingerprint refusal. At `fccf0ee`, all fifteen CI jobs passed and the regression passed again. These results establish the stated rejection/rollback cases, with no transaction committed. [First native result](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46573272442/job/142389359614) · [Complete passing repeat](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46574469079)

Full security descriptors/SACLs, extended attributes, competing stream/security/namespace actors, links/reparse races, process interruption, physical power loss, recovery states and integration with backup policy remain unqualified. Windows replacement and restore remain disabled. A different writer design requires new positive qualification.
