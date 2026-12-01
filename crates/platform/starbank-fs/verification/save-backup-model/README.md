# Native save and backup model

This TLA+ model checks part of VO-05 under EVS-1. It covers one active-bank overwrite or restore into an existing authorized macOS target. The three initial cases are a save that requires a backup, an approved save that requires none, and a restore that requires a reversal backup. The initial backup policy is already resolved for this attempt. The model uses a single cooperative operation, one optional competing write, and one optional process termination. Same bytes under a different file identity count as a different version.

## Run

Use the TLA+ Tools v1.7.4 release jar and a Java 21 JDK; the executed toolchain below is Temurin 21.0.8+9. The script checks the jar SHA-256 before compilation, compiles only the two fixed Java verification sources into a private temporary directory, uses TLC 2.19 with one worker, and leaves the checked configurations, classes, state files and logs there for inspection. Set `TMPDIR` to task-owned temporary storage and remove that storage after the JVMs finish. No jar or compiled class belongs in the repository.

TLC 2.19 exports its local fingerprint table through Java RMI. The fixed launcher sets the advertised hostname before initializing the RMI factory/export path, installs a global socket factory once, and only then invokes `TLC.main`. Every server socket binds explicitly to numeric IPv4 `127.0.0.1`; the factory checks and logs the actual bound address. Every client target must equal that literal before address/socket construction, and connection uses numeric address bytes and `Proxy.NO_PROXY`, without DNS or default SOCKS proxy selection. Installation or binding failures are fatal, and every model invocation must emit an observed loopback binding. There is no default-factory fallback or selectable launcher. The self-test exports a remote object, calls its stub, checks the server-observed client address and both socket-factory counters, then unexports it; a direct local invocation cannot satisfy it. It also rejects nonliteral/nonloopback targets, installs a rejecting default proxy selector to detect accidental proxy routing and restores it afterward, and verifies that a second factory installation fails.

This restricts RMI exposure to the local host. Other local processes can still reach the ephemeral listener; it is neither authentication nor a network sandbox. Setting `java.rmi.server.hostname` alone would only affect advertised references, not restrict the bind address. The factory contract and initialization order follow [Java 21 RMI](https://docs.oracle.com/en/java/javase/21/docs/api/java.rmi/java/rmi/server/RMISocketFactory.html), [UnicastRemoteObject](https://docs.oracle.com/en/java/javase/21/docs/api/java.rmi/java/rmi/server/UnicastRemoteObject.html) and [JLS 12.4.1](https://docs.oracle.com/javase/specs/jls/se21/html/jls-12.html#jls-12.4.1); the pinned [TLC fingerprint superclass](https://github.com/tlaplus/tlaplus/blob/v1.7.4/tlatools/org.lamport.tlatools/src/tlc2/tool/fp/FPSet.java) uses that default export path.

Compilation uses `--release 21 -proc:none -implicit:none -Xlint:all,-path -Werror`. Only path lint is excluded because the checksum-pinned jar manifest references the absent optional `CommunityModules.jar`, unused by these models; authored-source warnings remain fatal. The runner's fixed classpath separator supports its existing POSIX macOS/Linux execution, not Windows shell invocation. The normal model and three counterexample checks require no external service.

```sh
sh crates/platform/starbank-fs/verification/save-backup-model/run.sh /path/to/tla2tools.jar
```

The normal model must exit successfully. Each negative control must reach the specific invariant violation expected by the runner. The fault switches apply only to the model. The TxF selector also runs one expected reachability witness with `Fault = "None"`; it must violate only its named negated reachability assertion.

## Source boundaries

| Model transition | Implementation |
| --- | --- |
| `Approve` and `PolicyReject` | The desktop revalidates the active document, revision, path and consent. Restore prepares the selected scoped snapshot and rechecks the selected bytes against catalog integrity immediately before capturing a reversal. The model groups policy refusal before a live write and abstracts parsing, confirmation and identity checks as observations. [Save host](../../../../../apps/starbank-desktop/src-tauri/src/save.rs#L229) · [Restore host](../../../../../apps/starbank-desktop/src-tauri/src/backup.rs#L199) · [Native restore](../../src/backup_catalog.rs#L288) |
| `CaptureBackupBytes`, `RecordBackup` and `BackupFailure` | Protected overwrite and restore capture the current expected bytes. After exclusive backup creation and read-back, the sidecar must also publish with a verified receipt before live storage is called. Uncertain backup creation and rejected or uncertain metadata stop the attempt. The two success steps are observations of the original captured bytes and the associated metadata. Naming collisions and attempts to write individual backup files are abstracted into their eventual outcomes. [Backup policy](../../../../domain/starbank-backup/src/operations.rs#L102) · [Exclusive sidecar](../../src/backup_storage.rs#L60) |
| `Stage` and `KnownNativeReject` | Native storage stages the new bytes in a sibling under the directory lease, checks the expected fingerprint and staged metadata, and then reaches the Staged checkpoint. A known pre-publication failure or a recognized no-effect publication failure returns `RejectedUnchanged`. Cleanup can leave a candidate sibling if removing it fails. A competing writer detected here can already have changed the live path. [Native writer](../../src/native/commit.rs#L72) · [Stage cleanup](../../src/native/stage.rs#L74) |
| `Exchange`, `AmbiguousExchange` and `ExternalRace` | After the last pre-publication check, APFS exchange can still displace a competing version. Unknown native rename results return `CommitUncertain`; the model allows exchange to have happened or stayed unapplied. A competing write may also occur after exchange, or after successful read-back and before editor acknowledgement. The modeled sibling holds what was displaced, while the adapter's uncertain result supplies a recovery location for inspection. [Publication](../../src/native/commit.rs#L125) · [Late writer tests](../../src/native/commit/tests.rs#L160) |
| `DirectorySync`, `VerifyStorage` and `PostPublicationFailure` | A verified receipt follows the directory sync, read-back of the candidate and a check of the displaced expected file, including security metadata. Publication followed by a failed sync or observation is uncertain. Verified storage describes what the writer observed, since external writes can still occur later. [Sync and receipt](../../src/native/commit.rs#L144) · [Displaced-file verification](../../src/native/commit.rs#L249) |
| `HostFinish`, `RetryBeforeReopen` and `Reopen` | Only verified storage permits the desktop to acknowledge the save or activate the restored editor. An uncertain active write invalidates its expected fingerprint. A new authorized open can supply a fresh fingerprint. The model ends the old attempt and checks retry admission before a fresh open. An acknowledgement failure also leaves the verified write requiring reopen. [Save acknowledgement and uncertainty](../../../../../apps/starbank-desktop/src-tauri/src/save.rs#L358) · [Restore acknowledgement](../../../../../apps/starbank-desktop/src-tauri/src/backup.rs#L313) |
| `Crash` | Process death stops the attempt without editor acknowledgement. For the Staged, Published and DirectorySynced cuts, the concrete fixture verifies the live and sibling bytes and lease release after SIGKILL. A separate actual process-kill fixture now covers verified backup payload publication before its sidecar, and verified sidecar publication before the live commit, including catalog restart and unique retry. The verified-before-acknowledgement cut remains model-only. [Live-writer process test](../../src/native/commit/tests.rs#L216) · [Backup process test](../../src/backup_storage/tests/process.rs) · [Executed backup scope](../NATIVE_STORAGE.md#backup-payload-and-sidecar-interruption) |

The model checks that protected exchange requires verified backup bytes and a recorded sidecar, restored bytes come from a checked selection, known rejection performs no exchange, successful acknowledgement follows verified storage, and uncertainty prevents blind retry. It also checks retained displaced versions, modeled crash cuts, and that only exchange or an external write changes the live version. With weak fairness on the union of progress steps, the attempt eventually reaches a terminal state. A terminal state may be failure or process death. An explicit reopen after the terminal state is outside this fairness assumption.

Symbolic versions represent identity, bytes and required security observations. The model assumes native operations implement the modeled exchange and observation contracts and limits competing changes to the live path. Sidecar or staging-path tampering, multiple competing writers, repeated transactions, Save As, Windows/Linux replacement, filesystem failure details, physical power loss and refinement of Rust or kernel implementations remain outside scope. Model checks and native fault-injection tests provide separate evidence.

## Observed result

At `e2cf03533264146e23815f38f1353c2d5c829555` plus this verification directory, TLC 2.19 (revision `5a47802`) on macOS 14.7.2 arm64 and Temurin 21.0.8 completed with 568 generated states, 298 distinct states, depth 11 and an empty queue. The temporal checks also completed. The normal configuration exited zero. Each negative control exited 12 with its expected violation:

| Model-only fault | Invariant violated |
| --- | --- |
| `SkipBackup` | `ProtectedExchangeHasRecordedBackup` |
| `IgnoreDisplacedConflict` | `VerifiedAfterSyncAndBothObservations` |
| `BlindRetry` | `RetryRequiresReopen` |

On the same clean source revision, the following Rust 1.100.0 command passed 32 tests. The process-kill worker is ignored during discovery and invoked by its parent test.

```sh
cargo +1.100.0 test --offline --locked -p starbank-fs -p starbank-backup
```

## Windows TxF protocol model

`SaveBackupTxF.tla` is an opt-in candidate model for WP-07 and VO-05. It retains the save-with-policy-backup, save-without-policy-backup and restore cases. It models in-place publication through one transaction, so there is no displaced-file sibling. The default runner still selects the APFS model.

```sh
sh crates/platform/starbank-fs/verification/save-backup-model/run.sh /path/to/tla2tools.jar txf
```

| TxF transition | Boundary |
| --- | --- |
| `CapturePolicyBackup`, `RecordPolicyBackup` | Model the payload and sidecar required by `BackupCatalog::overwrite` or `restore`. A restore must confirm the selected backup. `NativeBackupEffect` separates any verified policy backup ID from the live commit outcome. [Backup policy](../../../../domain/starbank-backup/src/operations.rs) · [Native effect](../../src/backup_catalog.rs) |
| `PersistEvidence` | Independently verify private opening and prepared copies, then persist the attempt record before any transacted mutation. This also applies when the backup policy is off or was satisfied by a prior save. The copies belong to the planned protocol and are separate from user-visible backup history. |
| `PrepareTransaction`, `EnterCommitCall` | A live opening match abstracts checking the expected parent, file identity, security observation and digest inside the transaction. The transaction prepares the candidate without publishing it. An explicit abort plus fresh opening verification before the call maps to `RejectedUnchanged`; cancellation can also complete before the call. No cancellation, automatic rollback or retry can complete after entering the commit call. [Qualified opening check](../../src/windows/transaction_qualification.rs) |
| `KernelPublishAndRelease`, `CommitConfirmed`, `CommitResultUnknown` | Kernel publication/release enters `KernelReleased` while caller confirmation remains false. An outside writer may win before the caller observes return. Confirmation changes only the phase/confirmation flag and cannot overwrite that external version. An unknown result keeps already published data and terminates as `CommitUncertain`, even if an external observer might later establish its outcome. A confirmed result enters a separate readback phase. |
| `ExternalRace`, `VerifyStorage`, `PostCommitUncertain` | A later external writer may win before strict readback. Success requires confirmation and a readback of the candidate with its required identity, bytes and metadata. A mismatch leaves the external version and recorded evidence available. A later write after verified readback does not change what that readback established. The verified receipt has no displaced-file path. Today `CommitIssue` exposes one recorded location, so representing the evidence pair requires production receipt work. [Postcommit feasibility](../WINDOWS_TRANSACTION_FEASIBILITY.md#separate-postcommit-verification-candidate) · [Outcome types](../../src/contract.rs) |
| `Crash`, `HostFinish`, `RetryBeforeReopen` | Process death loses editor acknowledgement. Before modeled kernel release, an in-call crash allows the opening or candidate version. After release but before caller return, it can retain an external winner with publication true and confirmation false. These conservative in-call states remain separate from the qualified native pre-call and confirmed post-call cuts. Successful editor acknowledgement requires verified storage, and unfinished acknowledgement or uncertain storage requires a trusted reopen before another attempt. [Process-cut scope](../WINDOWS_TRANSACTION_FEASIBILITY.md#owned-writer-process-interruption-plan) |

The model assumes reliable bounded identity, byte and required metadata observations, that the transaction excludes outside data writers from the successful inside check until modeled kernel release, and that the verified attempt record and copies survive the modeled process death. It allows one competing writer and one crash. It abstracts recovery cleanup, later attempts, ACL/stream races, physical power loss, storage cache behavior and transitional Windows support for TxF. The model neither implements a production writer nor proves its persistence, exclusion or device premises.

Restore selection validation is an input premise: `Approve` marks restore approval as checked, so the selection invariant checks ordering after that assumed approval rather than detecting an invalid or stale selected backup. `KernelReleased` conservatively admits an outside writer before caller-observed return; no program-side gate is claimed to measure that exact native interval. The existing native external-data case runs after observed successful commit and before strict verification, not inside the syscall. Termination uses weak fairness over `Advance`, now including `KernelPublishAndRelease` as well as cancellation and process death. It does not prove normal kernel calls finish or that completion occurs without those terminal actions.

### Historical observed model check

On macOS 14.7.2 arm64 with Temurin Java 21.0.8, the checksum-verified TLA+ Tools 1.7.4 jar ran TLC 2.19 (revision `5a47802`) against `846edd04486e3a6d74d3c7bf9f80a0a425cc4e09` plus the then-working model sources later committed in `d01ee5f`. Both normal configurations finished their temporal checks, emptied the queue and exited zero.

| Model | Generated states | Distinct states | Depth |
| --- | ---: | ---: | ---: |
| APFS default | 568 | 298 | 11 |
| Windows TxF candidate | 945 | 490 | 15 |

All three APFS fault controls and all four TxF fault controls exited 12. The TxF traces reached the expected violations:

| Fault | Invariant | Last step in the trace |
| --- | --- | --- |
| `SkipEvidence` | `TxBoundaryRequiresRecordedEvidence` | A save without policy backup entered `TxPrepared` with no attempt record. |
| `IgnorePostCommitMismatch` | `VerifiedRequiresCandidateObservation` | A later external write won after confirmed commit, then readback accepted it as the candidate. |
| `RollbackAfterCall` | `NoRollbackAfterCommitCall` | A fault replaced a confirmed publication with the opening version and reported an unchanged rejection. |
| `BlindRetry` | `RetryRequiresReopen` | An unverified abort produced an uncertain outcome, then a retry was admitted without reopening. |

Checked source SHA-256 values:

| File | SHA-256 |
| --- | --- |
| `SaveBackup.tla` | `abb8277cee0c1bfa3b15d2aabfc223beb153dd5b75267e559969a293a8cfadda` |
| `SaveBackup.cfg` | `61e6e80707a0172c69bd4b6d671937f40382c8a7531d35026e9982b7546ad076` |
| `SaveBackupTxF.tla` | `d90f7d1726c3ef173e4d1530a8653730ea52628e44434e0d9595194467fb8633` |
| `SaveBackupTxF.cfg` | `58dc54784e28d3186d9d7ca50570ed9ce6ebf6dcfbad0d655284502c7c921059` |
| `run.sh` | `ecead4a8341dbb014c2f4b90dd03f62999766c13f72b26614bd52bcafd46be0d` |

The completed model check establishes the stated bounded invariants. Native during-call process death, device durability and the production receipt and backup protocol still require separate qualification.

### Kernel-release window correction — executed 2026-12-01

On macOS 14.7.2 (23H311) arm64 with Temurin 21.0.8+9, the existing SHA-256-verified TLA+ Tools 1.7.4 jar ran TLC 2.19 (revision `5a47802`) with the corrected TxF model and the unchanged APFS model. Both `run.sh ... txf` and `run.sh ... apfs` exited zero after their normal and expected-negative checks. Both normal runs completed their temporal checks with an empty queue:

| Model | Generated states | Distinct states | Depth |
| --- | ---: | ---: | ---: |
| APFS default, unchanged | 568 | 298 | 11 |
| TxF with unconfirmed kernel release | 1,077 | 559 | 16 |

All three APFS fault controls and all four TxF fault controls again exited 12 for their expected invariant. The corrected TxF traces ended as follows:

| Fault | Expected invariant | Last transition |
| --- | --- | --- |
| `SkipEvidence` | `TxBoundaryRequiresRecordedEvidence` | `PrepareTransaction` without recorded evidence |
| `IgnorePostCommitMismatch` | `VerifiedRequiresCandidateObservation` | `VerifyStorage` accepted an external version |
| `RollbackAfterCall` | `NoRollbackAfterCommitCall` | `LateRollbackFault` from `KernelReleased` |
| `BlindRetry` | `RetryRequiresReopen` | `RetryBeforeReopen` admitted an uncertain attempt |

The additional `KernelReturnGapCrash` configuration kept `Fault = "None"` and appended only `KernelReturnGapCrashNotReached`. It exited 12 for that named assertion, with no other invariant violation. Its final three actual transitions were `KernelPublishAndRelease` → `ExternalRace` → `Crash`. The final state retained `live = "External"`, `published = TRUE`, `confirmed = FALSE`, `crashAt = "KernelReleased"`, recorded evidence and `trusted = FALSE`. TLC reached the witness at depth 11 after 671 generated/371 distinct states; this expected early stop is not a complete state-space count. It proves that the formerly excluded symbolic window is explored, not that native inside-syscall timing was measured.

The first sandboxed attempt stopped before state exploration because Java could not bind TLC's ephemeral RMI fingerprint listener. The same checked sources completed under the authorized local-runtime execution. The downloaded jar, failed/complete runs and logs stayed in task-owned temporary storage and were removed after recording this evidence; no binary is vendored.

Checked source SHA-256 values for this execution:

| File | SHA-256 |
| --- | --- |
| `SaveBackup.tla` | `abb8277cee0c1bfa3b15d2aabfc223beb153dd5b75267e559969a293a8cfadda` |
| `SaveBackup.cfg` | `61e6e80707a0172c69bd4b6d671937f40382c8a7531d35026e9982b7546ad076` |
| `SaveBackupTxF.tla` | `d1aed7b1783e947c0819f381aba93b61e22ce2fd6e80ae04832c2f05c7baadf8` |
| `SaveBackupTxF.cfg` | `58dc54784e28d3186d9d7ca50570ed9ce6ebf6dcfbad0d655284502c7c921059` |
| `run.sh` | `6dfad679cb1d9a28cbe8bc9efcebbe13e5b0bac50ed61c8900ea25b356083598` |

The evidence-persistence and restore-approval premises remain explicit. Production outcome/evidence-pair handling, actual interruption during native commit and device durability remain unqualified.

### Loopback launcher — executed 2026-12-01

On macOS 14.7.2 (23H311) arm64, Temurin JDK 21.0.8+9 compiled both fixed Java sources with the flags above. Each selector's real RMI self-test passed, observing both server and client factory routes and the server-reported peer `127.0.0.1`, while a default proxy selector that throws on selection remained installed. Both full suites were rerun after review identified and removed the default socket constructor's possible SOCKS route. All ten TLC invocations logged a checked server socket bound to `127.0.0.1`, including the seven fault controls and the reachability witness. Both runner commands exited zero. No model or configuration changed in this batch.

| Normal model | Generated | Distinct | Depth | Result |
| --- | ---: | ---: | ---: | --- |
| APFS | 568 | 298 | 11 | Temporal checks completed, queue empty, exit 0 |
| TxF | 1,077 | 559 | 16 | Temporal checks completed, queue empty, exit 0 |

| Expected exit-12 run | Generated | Distinct | Depth | Named violation |
| --- | ---: | ---: | ---: | --- |
| APFS `SkipBackup` | 60 | 48 | 4 | `ProtectedExchangeHasRecordedBackup` |
| APFS `IgnoreDisplacedConflict` | 266 | 163 | 7 | `VerifiedAfterSyncAndBothObservations` |
| APFS `BlindRetry` | 117 | 78 | 5 | `RetryRequiresReopen` |
| TxF `SkipEvidence` | 80 | 60 | 4 | `TxBoundaryRequiresRecordedEvidence` |
| TxF `IgnorePostCommitMismatch` | 751 | 412 | 12 | `VerifiedRequiresCandidateObservation` |
| TxF `RollbackAfterCall` | 586 | 324 | 10 | `NoRollbackAfterCommitCall` |
| TxF `BlindRetry` | 504 | 282 | 9 | `RetryRequiresReopen` |
| TxF `KernelReturnGapCrash`, `Fault = "None"` | 671 | 371 | 11 | `KernelReturnGapCrashNotReached` |

The witness again ended `KernelPublishAndRelease` → `ExternalRace` → `Crash`; these early-stop counts are not complete state-space counts. The jar checksum and all four model/configuration hashes match the kernel-release execution above. Checked launcher/runner SHA-256 values:

| File | SHA-256 |
| --- | --- |
| `StarbankTlcLoopback.java` | `63f5d44212cdf07d34d01ba1ce6f9941fe9b7600476408193e811f34af31e96c` |
| `StarbankTlcLoopbackTest.java` | `49c6524003407dcdba176d0266cb9e8d5f46322c1de045d8c156f71e54b1eda8` |
| `run.sh` | `58b14b4eb88c5ea7958d08f2362204b1a95a6b8e1030c977ee08897c0156ef4a` |

The first strict compilation stopped on the optional manifest path warning before executing Java. After the narrow lint exclusion, the authorized local headless executions completed. Task-owned downloaded jar, classes, logs and state files were removed after recording the evidence and JVM retirement. No native inside-syscall or durability claim follows.

At `24858ab`, the [hosted Source checks job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46731647371/job/142944342808) passed on Ubuntu Linux x64 with exact Temurin JDK 21.0.8+9. Both real RMI self-tests and all ten TLC invocations passed their checks. Normal APFS and TxF results matched the local counts above: 568/298 states at depth 11 and 1,077/559 at depth 16, respectively. The seven fault controls and `Fault=None` witness reached their named expected violations. This also qualifies the supervisor's Linux normal-completion process-group retirement and task-owned scratch cleanup. Hosted Linux timeout and cancellation cleanup remain unverified. The earlier local macOS supervisor normal-exit probe failed safely when signalling a zombie-only group was refused; that failure is preserved in the [CI tool evidence](../../../../../docs/verification/DEPENDENCIES.md#formal-verification-ci-tools), separately from the passing Linux run.
