# Guarded Windows adjacent history

WP-07 / REQ-BACKUP-02, with REQ-SAVE-02 read and publication boundaries.

The desktop can create guarded adjacent batch backups on qualified local NTFS directories below the drive root. History and snapshot export need their own read authority; a displayed path or an advisory presence scan does not grant it. These APIs prepare that boundary. Windows history controls remain disabled until the native cases and application integration qualify.

`WindowsSourceReadGuard::open_expected` admits the retained source only when its file observation, parent ID and exact terminal name match the previously trusted fingerprint. It compares metadata and identifiers without rereading or rehashing the live bank. Source and ancestry handles remain alive during history reads. Their sharing policy does not lock named streams, every security attribute or drive-letter mappings.

Enumeration opens a fresh synchronous list handle relative to the retained grandparent and checks the actual parent's identity. It uses `NtQueryDirectoryFile(FileNamesInformation)`, rather than reopening a DOS path or cloning a shared enumeration cursor. Only a successful, nonempty, bounded `IO_STATUS_BLOCK.Information` prefix is parsed. Only `STATUS_NO_MORE_FILES` ends enumeration; partial results and other errors refuse. Native DWORD-aligned offsets and counted UTF-16 names are checked before use. The existing catalog's 10,000-entry limit remains. Bare drive-root sources are unsupported here, matching guarded adjacent publication. [Query contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntquerydirectoryfile) · [Native record layout](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_names_information)

The list handle is explicitly synchronous, with `SYNCHRONIZE` access and the pinned cap-primitives implementation's synchronous open mode. An impossible `STATUS_PENDING` result fails stop before kernel output storage could be dropped. Ordinary filesystem, status, byte-count and record errors return typed failures. This assumes the documented Windows synchronous I/O contract; it is not a proof of arbitrary drivers or kernel behavior.

Sidecar and snapshot reads open distinct immediate siblings relative to the retained parent, check observations before/after reading and against the reopened name, and compute the actual payload digest. `NativeBackupCatalog::load_guarded_adjacent` uses only that read policy. `read_verified_guarded_adjacent` rechecks the entire reviewed record, recorded length and digest through the same validation used by existing backup reads. A closed storage mode rejects every write and metadata publication before effects. The incidental native restore constructor change preserves selected-folder precedence and existing policies.

## Acceptance and current evidence

Rust 1.100.0 locked/offline Windows MSVC all-target check, strict Clippy and warnings-denied rustdoc passed. The macOS filesystem suite passed 35 tests with four expected ignored environment-specific cases; strict all-target Clippy, rustdoc, formatting and whitespace checks passed. Four pure parser tests also passed from the exact source on macOS, covering Unicode/surrogate names, every truncated prefix, invalid lengths/delimiters and invalid offsets/tails. These are not native Windows execution.

Three exact ignored cases are selected individually by Windows CI, each with `--no-tests fail` and immediate failure propagation:

- `windows::read_directory::tests::local_ntfs_guarded_adjacent_directory_reads`: reduced-token NTFS, interleaved independent multi-page readers plus a fresh third enumeration, Unicode names, guarded sibling reads, source/parent/self refusal, same-byte replacement refusal, blocked parent rename and unchanged source, named stream and backup pair.
- `backup_storage::guarded_tests::guarded_history_storage_rejects_all_trait_writes_without_effects`: both commit intents and metadata publication refuse; no extra directory entries or changes to the live bank and existing pair.
- `guarded_adjacent_history_reads_and_copies_reviewed_bytes_without_changing_live_source`: real guarded UTF-16 backup 001, live 007, fresh catalog verification, exact independent create-only copy, occupied destination refusal, changed sidecar/payload and foreign source/record refusal, and retained source/named-stream/catalog bytes.

Native NTFS results are pending. No Windows history, managed backup, replacement or restore capability was enabled by this backend change.
