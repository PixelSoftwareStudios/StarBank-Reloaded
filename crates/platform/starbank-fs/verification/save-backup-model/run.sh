#!/bin/sh
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    printf 'Usage: sh %s /path/to/tla2tools.jar [apfs|txf]\n' "$0" >&2
    exit 2
fi
case "${2:-apfs}" in
    apfs) model=SaveBackup ;;
    txf) model=SaveBackupTxF ;;
    *) printf 'Unknown save model: %s\n' "$2" >&2; exit 2 ;;
esac

jar_dir=$(CDPATH='' cd -- "$(dirname -- "$1")" && pwd)
jar="$jar_dir/$(basename -- "$1")"
model_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
expected_sha=936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88
LC_ALL=C
export LC_ALL
if ! printf '%s  %s\n' "$expected_sha" "$jar" | shasum -a 256 -c >/dev/null; then
    printf 'Expected TLA+ Tools v1.7.4 with SHA-256 %s.\n' "$expected_sha" >&2
    exit 1
fi

run_dir=$(mktemp -d "${TMPDIR:-/tmp}/starbank-save-backup-model.XXXXXXXX")
mkdir "$run_dir/launcher"
# The pinned jar advertises optional CommunityModules.jar, unused by these models.
# Suppress only its missing manifest path warning; authored-source warnings fail.
javac --release 21 -proc:none -implicit:none -Xlint:all,-path -Werror \
    -classpath "$jar" -d "$run_dir/launcher" \
    "$model_dir/StarbankTlcLoopback.java" "$model_dir/StarbankTlcLoopbackTest.java"
java -classpath "$run_dir/launcher:$jar" StarbankTlcLoopbackTest
cp "$model_dir/$model.tla" "$model_dir/$model.cfg" "$run_dir/"
cd "$run_dir"
printf 'TLC logs and state files are in %s\n' "$run_dir"

check() {
    run_name=$1
    check_status=0
    java -XX:+UseParallelGC -Xmx512m \
        -classpath "$run_dir/launcher:$jar" StarbankTlcLoopback \
        -workers 1 -seed 1 -fp 0 -coverage 1 \
        -metadir "$run_name-states" -config "$run_name.cfg" "$model.tla" \
        > "$run_name.log" 2>&1 || check_status=$?
    if ! grep -Eq '^Starbank TLC RMI bound: 127\.0\.0\.1:[[:digit:]]+$' "$run_name.log"; then
        printf 'Missing observed loopback RMI binding in %s\n' "$run_name.log" >&2
        cat "$run_name.log" >&2
        return 1
    fi
    return "$check_status"
}

check "$model" || { cat "$model.log" >&2; exit 1; }
if ! grep -F 'Model checking completed. No error has been found.' "$model.log"; then
    cat "$model.log" >&2
    exit 1
fi
grep -E '^([[:digit:]]+ states generated,|The depth of the complete state graph search)' "$model.log"

counterexample() {
    fault=$1
    invariant=$2
    sed "s/^CONSTANT Fault = \"None\"$/CONSTANT Fault = \"$fault\"/" \
        "$model.cfg" > "$fault.cfg"
    status=0
    check "$fault" || status=$?
    if [ "$status" -ne 12 ] || ! grep -Fq "Invariant $invariant is violated." "$fault.log"; then
        cat "$fault.log" >&2
        exit 1
    fi
    printf 'Expected counterexample found for %s (%s)\n' "$fault" "$invariant"
}

kernel_return_gap_witness() {
    witness=KernelReturnGapCrash
    invariant=KernelReturnGapCrashNotReached
    cp "$model.cfg" "$witness.cfg"
    printf '\nINVARIANT %s\n' "$invariant" >> "$witness.cfg"
    if ! grep -Fxq 'CONSTANT Fault = "None"' "$witness.cfg"; then
        printf 'Kernel-return reachability witness requires Fault=None.\n' >&2
        exit 1
    fi
    status=0
    check "$witness" || status=$?
    if [ "$status" -ne 12 ] || ! grep -Fq "Invariant $invariant is violated." "$witness.log"; then
        cat "$witness.log" >&2
        exit 1
    fi
    printf 'Expected Fault=None witness found for kernel release, external race and unconfirmed crash (%s)\n' "$invariant"
}

case "$model" in
    SaveBackup)
        counterexample SkipBackup ProtectedExchangeHasRecordedBackup
        counterexample IgnoreDisplacedConflict VerifiedAfterSyncAndBothObservations
        ;;
    SaveBackupTxF)
        counterexample SkipEvidence TxBoundaryRequiresRecordedEvidence
        counterexample IgnorePostCommitMismatch VerifiedRequiresCandidateObservation
        counterexample RollbackAfterCall NoRollbackAfterCommitCall
        kernel_return_gap_witness
        ;;
esac
counterexample BlindRetry RetryRequiresReopen
