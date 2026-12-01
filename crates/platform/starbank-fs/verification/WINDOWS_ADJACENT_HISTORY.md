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

## Application preparation

The desktop now has a separate strict-boolean history capability, preserving the existing managed-backup and restore gates. Windows remains explicitly disabled until native qualification. Its prepared implementation admits the selected source against the trusted fingerprint, revalidates any matching published inventory root using retained ancestor identities, and loads adjacent history only. Explicitly opened paths retain their fingerprint-bound authority. An active inventory scan refuses admission. The picker preflight releases its source guard; after selection, publication reacquires and rechecks the source and complete reviewed record, validates the bank XML and uses the existing exclusive-create writer. No guard spans user interaction.

The history DTO declares `adjacent_only` on Windows and `all_authorized` for the existing macOS/Linux search. The dialog's one additional sentence identifies the actual bank-folder search boundary, including empty results. Unsupported managed history does not invent an unavailable-folder count; actual managed-folder read failures retain their existing report. Unknown scope tags reject, and legacy replies retain their previous all-authorized meaning.

Final local application checks passed on Rust 1.100.0: 132 macOS tests, all-target checks and strict Clippy, plus Windows MSVC all-target compilation and strict Clippy. Native Windows execution is still pending. Three additional exact ignored app cases have list preflights before execution:

- `inventory::held_source::tests::local_ntfs_held_inventory_root_refuses_replacement`: actual published inventory, current/explicit sources and busy-scan refusal, then replacement of an authorized root while the source file and its immediate parent retain their identities.
- `backup::windows_history::tests::local_ntfs_history_copy_preserves_dirty_editor_live_bank_and_named_stream`: actual backup 001, live 007 and dirty editor 009, exact independent output, occupied destination refusal, retained Raw/Undo state and named stream.
- `backup::windows_history::tests::local_ntfs_history_export_refuses_stale_target_record_and_source_after_picker`: stale target, changed record/payload and externally changed source refuse without replacing the destination or editor; the simulated picker interval permits an external source write, proving preflight guards were released.

The Windows-branded production renderer passed all 27 headless Chromium contexts with Node 24.22.3 and Chromium 159. Four new cases use explicitly synthetic IPC to verify the independent capability, exact target/record index, adjacent-only scope for populated/empty lists, cancellation/refusal/stale-target/success behavior and retained dirty Raw state. They also preserve disabled restore, overwrite and managed settings. Nineteen focused transport/capability tests, desktop TypeScript, Biome and whitespace checks passed. These renderer cases do not establish native Windows dialogs or storage behavior. The six native cases above remain the activation gate.
