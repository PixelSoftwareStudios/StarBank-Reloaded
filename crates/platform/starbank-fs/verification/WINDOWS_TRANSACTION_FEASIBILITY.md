# Windows transactional write feasibility

WP-07 / REQ-SAVE-02 and REQ-BACKUP-02. This is a test-only experiment. Windows production replacement and restore remain unavailable.

The next question is whether an existing unnamed stream can be updated transactionally while retaining the same file object, without copying security metadata onto a staged replacement. The acceptance case must prove actual reduced-token local NTFS behavior, not infer it from compilation or ordinary `ReplaceFileW` semantics. Microsoft documents isolated transactional writes and whole-file locking, but discourages depending on TxF and warns that power-fault integrity depends on storage/cache behavior. This experiment neither changes machine settings nor enables token privileges. [Isolation and locking](https://learn.microsoft.com/en-us/windows/win32/fileio/txf-basic-concepts) · [API availability warning](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createfiletransactedw) · [Power-fault limits](https://learn.microsoft.com/en-us/windows/win32/fileio/deploying-transactional-ntfs)

## Plan and acceptance

The ignored `windows::transaction_qualification::local_ntfs_transactional_write_handoff` case uses three owned temporary fixtures under the existing verified reduced token. Each bank has a Unicode name, hidden attribute and independently seeded named stream. The transaction, bridge and writer use noninheritable owned handles; the final held name is resolved to a bounded native UTF-16 volume-GUID path. Opening the transactional writer must match the held parent, terminal name, file identity, complete observation and digest before any mutation.

- Commit: prove the ordinary bridge denies leaf rename, write different-length bytes and set EOF inside the transaction, observe new bytes inside and old bytes outside, close the transactional writer, acquire the strict ordinary reader before commit, then verify exact new bytes through that reader and a fresh independent read. Retain the original file/parent identities, known attributes, creation time and named-stream bytes.
- Rollback: write an invalid partial prefix inside the transaction, prove the ordinary view remains unchanged, close the writer and roll back. A fresh read must equal the complete opening fingerprint and bytes, with the sentinel stream retained.
- Stale input: change the file externally before the transaction, prove the transactional view actually sees the external version, reject the old expected fingerprint before writing, roll back and independently verify the external version survived unchanged.

Any unavailable API, unsupported filesystem, sharing conflict or failed assertion fails the selected experiment; it does not silently skip or weaken the contract. The 15-second KTM timeout applies before transaction preparation and is not a commit deadline. The exact ignored case runs at the end of the Windows core CI job, after existing required qualification and documentation checks, using `--no-tests fail`.

## Executed local checks

On macOS arm64 with Rust 1.100.0 first on PATH, these commands passed with the existing pinned dependencies and installed MSVC target:

```sh
cargo check --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --all-targets
cargo clippy --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --locked --offline -p starbank-fs --target x86_64-pc-windows-msvc --no-deps
cargo fmt --all -- --check
```

Native Windows execution is pending. These checks do not prove TxF availability or the strict-reader handoff. Full security descriptors/SACLs, extended attributes, competing stream/security/namespace actors, links/reparse races, process interruption, physical power loss, recovery states and integration with backup policy remain unqualified. A passing feasibility case alone will not enable a product writer.
