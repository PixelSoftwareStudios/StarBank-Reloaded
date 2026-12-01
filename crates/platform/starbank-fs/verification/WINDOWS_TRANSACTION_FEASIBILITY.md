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

## Separate postcommit verification candidate

The failed precommit reader handoff is stronger than the existing no-lost-precommit-update contract requires. A new, separate test-only candidate verifies the expected opening fingerprint inside the transaction before writing, closes the writer, commits, then acquires the strict reader. An ordinary writer admitted after commit is a later operation. A failed/mismatched postcommit read must require uncertain-result handling and preserve evidence; it must never be treated as an unchanged rejection or trigger blind rollback. This does not revise the observed sharing refusal above. [Documented close/commit ordering](https://learn.microsoft.com/en-us/windows/win32/fileio/how-to-use-transactional-ntfs) · [Transactional exclusion and reader visibility](https://learn.microsoft.com/en-us/windows/win32/fileio/txf-basic-concepts)

The new ignored case is `windows::transaction_qualification::postcommit::local_ntfs_postcommit_verification_and_external_writers`:

- Commit shorter complete bytes after the checked write, EOF, flush and isolated-view assertions; then verify exact output and original object/known metadata through the strict reader opened under the retained parent.
- Use independent explicitly reduced-token ordinary actors. Both unnamed-stream and existing named-stream write-open controls must succeed with only the bridge held. Refresh the opening observation, mutate transactionally and close the writer; before commit both ordinary write-opens must fail with sharing violation or transactional conflict, never an unexplained access-denied result. Commit and verify; both open controls must succeed again after the verification reader closes.
- Commit prepared bytes, then allow an actual ordinary actor to write, flush and close a different external version before strict readback. Verify the same file identity, exact external bytes and mismatch against the prepared digest. Preserve and check actual independent opening/prepared fixture artifacts and leave the external version untouched. This demonstrates a verification conflict that requires uncertain policy; no production `CommitUncertain` receipt is generated by the probe.

The actor channel has a fifteen-second completion gate and all workers join before cleanup. Synchronous kernel I/O and KTM commit have no inferred deadline; the CI step supplies the outer execution limit. Native execution is pending. These three cases do not qualify full security metadata, all stream actors, namespace races, interruption/durability or product backup/recovery integration. Production Windows overwrite and restore remain disabled.

At `c6089bf`, the exact ignored positive case passed on native Windows under the verified reduced token. Its output records clean commit followed by strict exact readback, unchanged identity and the stated known metadata; ordinary unnamed/ADS write-open controls before and after the transaction; exclusion while the transactional writer was closed but the transaction remained active; and a real postcommit external version surviving verification with the opening/prepared artifacts retained. The independent old handoff-refusal, rollback and stale-input case passed too. This establishes the three stated feasibility scenarios, not a production writer or full metadata/durability qualification. [Native postcommit result](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46612413759/job/142520734433)

## Rich seeded metadata qualification plan

WP-07 / REQ-SAVE-02. The next test-only case is `windows::transaction_qualification::metadata::local_ntfs_transactional_rich_metadata_commit_and_rollback`. It uses two owned ordinary local NTFS files under the verified reduced token, without changing privileges or machine policy. It does not access owner banks or activate production writes.

Before each transaction, seed two nonempty binary EAs; a protected DACL containing both deny and allow ACEs; and three named streams including binary, Unicode-named and empty contents. Close every setup data writer, then use a separate held-parent metadata-only handle to set HIDDEN/SYSTEM/NOT_CONTENT_INDEXED, explicitly clear ARCHIVE, and install distinct 2000/2001/2002 creation/write/change sentinels. Capture and verify the actual baseline only after that handle closes. This avoids accidentally re-marking ARCHIVE while closing a dirty setup writer.

Commit acceptance requires the checked expected fingerprint before writing, isolated new/old byte views, successful commit and strict exact readback on the same file identity. Compare owner/group, ordered opaque DACL ACE bytes and requested control/protection flags, complete seeded EA maps and all named stream names/lengths/digests, plus exact creation time. Compare all supported attribute bits except the explicitly observed ARCHIVE transition, and require write/change times to differ from their old sentinels. Do not restore metadata to manufacture a pass.

Rollback acceptance writes a partial invalid prefix and truncates EOF transactionally, proves the ordinary view still has the old bytes, then rolls back. Independently require the exact opening fingerprint and bytes and all captured metadata. Last-access policy, audit SACLs, security resource attributes, concurrent metadata actors, arbitrary metadata, interruption and power-loss behavior remain outside this profile.

The EA helper accepts only its bounded ASCII-name/nonempty-value fixture profile, checks complete native enumeration and rejects partial statuses or malformed records; five pure parser cases cover truncations, links, names, deletion-like values, duplicates and budgets. Security snapshots compare real bytes while redacting identities from Debug. Stream reads bind volume-GUID paths and each stream's file ID to the retained source, checking complete inventories before/after payload reads. These helpers are test-only and do not establish general metadata-reading APIs. Native execution remains pending.

Rust 1.100.0 locked/offline Windows MSVC all-target checks, strict Clippy and warnings-denied rustdoc passed for the integrated case and helpers. A sole unused import in the test integration was removed before the final strict run. macOS all-target checks and all 35 filesystem tests passed with four expected environment-specific ignores; formatting and the 351-file source scan passed. These are compilation and portable regression results, not native Windows execution. The exact ignored rich-metadata case runs separately at the end of the Windows core job with `--no-tests fail`; its result must establish the seeded profile rather than inherit the earlier simpler probe's success.
