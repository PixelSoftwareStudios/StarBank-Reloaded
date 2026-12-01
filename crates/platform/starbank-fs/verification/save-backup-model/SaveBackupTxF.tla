---------------------------- MODULE SaveBackupTxF ----------------------------
CONSTANT Fault
VARIABLE s

Modes == {"SaveProtected", "SaveWithoutBackup", "Restore"}
Versions == {"Original", "Candidate", "External"}
Evidence == {"None", "OpeningVerified", "PairVerified", "Recorded"}
Phases == {"Preparing", "Check", "BackupBytes", "PlanReady", "TxPrepared",
           "CommitCall", "KernelReleased", "Published", "StorageVerified", "Done"}
Outcomes == {"Pending", "RejectedUnchanged", "Canceled", "BackupRejected",
             "BackupUncertain", "MetadataRejected", "MetadataUncertain",
             "EvidenceFailed", "CommitUncertain", "CommittedVerified", "ProcessCrashed"}
Faults == {"None", "SkipEvidence", "IgnorePostCommitMismatch",
           "RollbackAfterCall", "BlindRetry"}

ASSUME Fault \in Faults

Init ==
    \E mode \in Modes:
        s = [mode |-> mode, phase |-> "Preparing", live |-> "Original",
             backup |-> "None", restoreChecked |-> FALSE, evidence |-> "None",
             entered |-> FALSE, published |-> FALSE, confirmed |-> FALSE,
             rolledBack |-> FALSE, race |-> "None", observed |-> "Unknown",
             outcome |-> "Pending", editor |-> "Unchanged", trusted |-> TRUE,
             crashAt |-> "None", reopened |-> "Unknown", retry |-> "None"]

NeedsBackup == s.mode # "SaveWithoutBackup"

Approve ==
    /\ s.phase = "Preparing"
    /\ s' = [s EXCEPT !.phase = "Check",
                      !.restoreChecked = (s.mode = "Restore")]

CapturePolicyBackup ==
    /\ s.phase = "Check"
    /\ NeedsBackup
    /\ s.live = "Original"
    /\ s' = [s EXCEPT !.phase = "BackupBytes", !.backup = "BytesVerified"]

RecordPolicyBackup ==
    /\ s.phase = "BackupBytes"
    /\ s' = [s EXCEPT !.phase = "PlanReady", !.backup = "Recorded"]

PlanWithoutPolicyBackup ==
    /\ s.phase = "Check"
    /\ ~NeedsBackup
    /\ s' = [s EXCEPT !.phase = "PlanReady"]

PolicyBackupFailure ==
    \/ /\ s.phase = "Check"
       /\ NeedsBackup
       /\ s.live = "Original"
       /\ \E failure \in {"BackupRejected", "BackupUncertain"}:
              s' = [s EXCEPT !.phase = "Done", !.outcome = failure]
    \/ /\ s.phase = "BackupBytes"
       /\ \E failure \in {"MetadataRejected", "MetadataUncertain"}:
              s' = [s EXCEPT !.phase = "Done", !.outcome = failure]

PersistEvidence ==
    /\ s.phase = "PlanReady"
    /\ s.evidence # "Recorded"
    /\ s' = [s EXCEPT !.evidence = CASE s.evidence = "None" -> "OpeningVerified"
                                     [] s.evidence = "OpeningVerified" -> "PairVerified"
                                     [] OTHER -> "Recorded"]

EvidenceFailure ==
    /\ s.phase = "PlanReady"
    /\ s.evidence # "Recorded"
    /\ s' = [s EXCEPT !.phase = "Done", !.outcome = "EvidenceFailed"]

PrepareTransaction ==
    /\ s.phase = "PlanReady"
    /\ (s.evidence = "Recorded" \/ Fault = "SkipEvidence")
    /\ s.live = "Original"
    /\ s' = [s EXCEPT !.phase = "TxPrepared"]

KnownPrecommitReject ==
    /\ s.phase \in {"Check", "PlanReady"}
    /\ s' = [s EXCEPT !.phase = "Done", !.outcome = "RejectedUnchanged"]

CancelBeforeTransaction ==
    /\ s.phase \in {"Preparing", "Check", "BackupBytes", "PlanReady"}
    /\ s' = [s EXCEPT !.phase = "Done", !.outcome = "Canceled"]

(* Models an explicit abort and a fresh observation of the opening file. *)
VerifiedRollback ==
    /\ s.phase = "TxPrepared"
    /\ s.live = "Original"
    /\ \E outcome \in {"RejectedUnchanged", "Canceled"}:
           s' = [s EXCEPT !.phase = "Done", !.outcome = outcome, !.rolledBack = TRUE]

UnverifiedRollback ==
    /\ s.phase = "TxPrepared"
    /\ s' = [s EXCEPT !.phase = "Done", !.outcome = "CommitUncertain",
                      !.trusted = FALSE]

EnterCommitCall ==
    /\ s.phase = "TxPrepared"
    /\ s' = [s EXCEPT !.phase = "CommitCall", !.entered = TRUE]

(* Kernel publication/release may precede the caller's observation of return. *)
KernelPublishAndRelease ==
    /\ s.phase = "CommitCall"
    /\ s' = [s EXCEPT !.phase = "KernelReleased", !.live = "Candidate",
                      !.published = TRUE]

(* Confirmation cannot overwrite an external version admitted after kernel release. *)
CommitConfirmed ==
    /\ s.phase = "KernelReleased"
    /\ s' = [s EXCEPT !.phase = "Published", !.confirmed = TRUE]

(* The native call's reported failure does not prove whether it published. *)
CommitResultUnknown ==
    /\ s.phase \in {"CommitCall", "KernelReleased"}
    /\ \E applied \in IF s.published THEN {TRUE} ELSE BOOLEAN:
           s' = [s EXCEPT !.phase = "Done", !.outcome = "CommitUncertain",
                         !.published = applied, !.trusted = FALSE,
                         !.live = IF applied /\ ~s.published THEN "Candidate" ELSE s.live]

PostCommitUncertain ==
    /\ s.phase = "Published"
    /\ s' = [s EXCEPT !.phase = "Done", !.outcome = "CommitUncertain",
                      !.trusted = FALSE]

VerifyStorage ==
    /\ s.phase = "Published"
    /\ (s.live = "Candidate" \/ Fault = "IgnorePostCommitMismatch")
    /\ s' = [s EXCEPT !.phase = "StorageVerified", !.observed = s.live]

LateRollbackFault ==
    /\ Fault = "RollbackAfterCall"
    /\ s.phase \in {"KernelReleased", "Published"}
    /\ s' = [s EXCEPT !.phase = "Done", !.live = "Original",
                      !.outcome = "RejectedUnchanged", !.rolledBack = TRUE]

HostFinish ==
    /\ s.phase = "StorageVerified"
    /\ \E acknowledged \in BOOLEAN:
           s' = [s EXCEPT !.phase = "Done", !.outcome = "CommittedVerified",
                         !.editor = IF acknowledged THEN "Acknowledged" ELSE "NeedsReopen",
                         !.trusted = acknowledged]

Crash ==
    /\ s.phase # "Done"
    /\ \E applied \in IF s.phase = "CommitCall" THEN BOOLEAN ELSE {s.published}:
           s' = [s EXCEPT !.phase = "Done", !.outcome = "ProcessCrashed",
                         !.crashAt = s.phase, !.trusted = FALSE, !.editor = "Lost",
                         !.published = applied,
                         !.live = IF applied /\ ~s.published THEN "Candidate" ELSE s.live]

(* Exclusion ends at modeled kernel release, not at caller-observed return. *)
ExternalRace ==
    /\ s.phase \notin {"TxPrepared", "CommitCall", "Done"}
    /\ s.race = "None"
    /\ s' = [s EXCEPT !.live = "External",
                      !.race = CASE s.phase = "KernelReleased" -> "BeforeCommitReturn"
                                 [] s.phase = "Published" -> "BeforeReadback"
                                 [] s.phase = "StorageVerified" -> "AfterReadback"
                                 [] OTHER -> "BeforeTxCheck"]

RetryBeforeReopen ==
    /\ s.phase = "Done"
    /\ ~s.trusted
    /\ s.retry = "None"
    /\ s' = [s EXCEPT !.retry = IF Fault = "BlindRetry" /\ s.outcome = "CommitUncertain"
                                THEN "Admitted" ELSE "Blocked"]

Reopen ==
    /\ s.phase = "Done"
    /\ ~s.trusted
    /\ s' = [s EXCEPT !.trusted = TRUE, !.reopened = s.live]

Advance ==
    \/ Approve \/ CapturePolicyBackup \/ RecordPolicyBackup \/ PlanWithoutPolicyBackup
    \/ PolicyBackupFailure \/ PersistEvidence \/ EvidenceFailure \/ PrepareTransaction
    \/ KnownPrecommitReject \/ CancelBeforeTransaction \/ VerifiedRollback \/ UnverifiedRollback
    \/ EnterCommitCall \/ KernelPublishAndRelease \/ CommitConfirmed
    \/ CommitResultUnknown \/ PostCommitUncertain
    \/ VerifyStorage \/ LateRollbackFault \/ HostFinish \/ Crash

Next ==
    \/ Advance \/ ExternalRace \/ RetryBeforeReopen \/ Reopen
    \/ /\ s.phase = "Done"
       /\ UNCHANGED s

Spec == Init /\ [][Next]_s /\ WF_s(Advance)

TypeOK ==
    /\ s.mode \in Modes
    /\ s.phase \in Phases
    /\ s.live \in Versions
    /\ s.backup \in {"None", "BytesVerified", "Recorded"}
    /\ s.evidence \in Evidence
    /\ s.restoreChecked \in BOOLEAN
    /\ s.entered \in BOOLEAN
    /\ s.published \in BOOLEAN
    /\ s.confirmed \in BOOLEAN
    /\ s.rolledBack \in BOOLEAN
    /\ s.race \in {"None", "BeforeTxCheck", "BeforeCommitReturn", "BeforeReadback", "AfterReadback"}
    /\ s.observed \in Versions \cup {"Unknown"}
    /\ s.outcome \in Outcomes
    /\ s.editor \in {"Unchanged", "Acknowledged", "NeedsReopen", "Lost"}
    /\ s.trusted \in BOOLEAN
    /\ s.crashAt \in Phases \cup {"None"}
    /\ s.reopened \in Versions \cup {"Unknown"}
    /\ s.retry \in {"None", "Blocked", "Admitted"}
    /\ (s.phase = "Done") = (s.outcome # "Pending")

TxBoundaryRequiresRecordedEvidence ==
    (s.phase = "TxPrepared" \/ s.entered) => s.evidence = "Recorded"

ProtectedCommitHasRecordedBackup ==
    (s.entered /\ NeedsBackup) => s.backup = "Recorded"

RestoreCommitUsesCheckedSelection ==
    (s.entered /\ s.mode = "Restore") => s.restoreChecked

NoRollbackAfterCommitCall ==
    s.entered => /\ ~s.rolledBack
                  /\ s.outcome \notin {"Canceled", "RejectedUnchanged"}

VerifiedRequiresCandidateObservation ==
    (s.phase = "StorageVerified" \/ s.outcome = "CommittedVerified") =>
        /\ s.entered
        /\ s.published
        /\ s.confirmed
        /\ s.observed = "Candidate"

OnlyVerifiedAcknowledged ==
    s.editor = "Acknowledged" => s.outcome = "CommittedVerified"

UncertainRetainsEvidenceAndRequiresReopen ==
    s.outcome = "CommitUncertain" =>
        /\ s.evidence = "Recorded"
        /\ s.editor = "Unchanged"
        /\ s.trusted = (s.reopened # "Unknown")

RetryRequiresReopen == s.retry # "Admitted"

LaterExternalVersionSurvives ==
    s.race \in {"BeforeCommitReturn", "BeforeReadback", "AfterReadback"} => s.live = "External"

CrashMatchesCut ==
    s.outcome = "ProcessCrashed" =>
        /\ s.editor = "Lost"
        /\ s.trusted = (s.reopened # "Unknown")
        /\ CASE s.crashAt = "TxPrepared" -> ~s.published /\ s.live = "Original"
              [] s.crashAt = "CommitCall" ->
                     s.entered /\ s.live = IF s.published THEN "Candidate" ELSE "Original"
              [] s.crashAt = "KernelReleased" ->
                     s.published /\ ~s.confirmed /\ s.live \in {"Candidate", "External"}
              [] s.crashAt \in {"Published", "StorageVerified"} ->
                     s.published /\ s.confirmed /\ s.live \in {"Candidate", "External"}
              [] OTHER -> ~s.published

(* Only the expected-counterexample configuration checks this negated reachability witness. *)
KernelReturnGapCrashNotReached ==
    ~(s.outcome = "ProcessCrashed" /\ s.crashAt = "KernelReleased"
      /\ s.race = "BeforeCommitReturn" /\ s.live = "External"
      /\ s.published /\ ~s.confirmed)

LiveChangesOnlyOnCommitOrExternalRace ==
    [][s.live = s'.live \/ (~s.published /\ s'.published) \/ s.race # s'.race]_s

PublicationIsIrreversible == [][s.published => s'.published]_s

RecordedEvidenceIsRetained == [][s.evidence = "Recorded" => s'.evidence = "Recorded"]_s

EventuallyTerminates == <> (s.phase = "Done")
=============================================================================
