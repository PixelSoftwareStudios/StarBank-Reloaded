# StarBank CLI

Build from the repository root with `cargo build --locked -p starbank-cli`. The binary is named `starbank`. It operates on selected local files and can run without StarCraft II or the desktop app.

## Commands

| Command | Result |
|---|---|
| `inspect FILE` | Returns ordered sections, keys and value occurrences, exact XML-decoded lexemes, SHA-256, and signature status. |
| `validate FILE [--require-signature]` | Parses bank XML and checks the stored signature when its context is available. |
| `diff BEFORE AFTER` | Reports changed projected occurrences by zero-based position and whether the exact source bytes changed. |
| `discover [--root PATH]` | Enumerates local bank locations and distinguishes live files from backups. Linux requires `--root`. |
| `edit FILE --patch PATCH [--dry-run] [--output PATH \| --in-place]` | Applies a fingerprint-checked batch of value and structural changes through the editor. |
| `sign FILE [--dry-run] [--output PATH \| --in-place]` | Computes, inserts and verifies the signature for the intended destination context. |
| `export FILE --output PATH [--dry-run]` | Prepares and verifies a new bank copy. |
| `backup create FILE` | Verifies a timestamped adjacent snapshot and records its metadata. |
| `backup list FILE [--verify]` | Lists recorded adjacent snapshots. `--verify` checks their length and SHA-256. |
| `backup restore FILE BACKUP --expected-current-sha256 SHA [--expected-backup-sha256 SHA] [--dry-run]` | Verifies the selected backup and its target. An actual restore first commits a reversal snapshot. |
| `map inspect FILE` | Reads declared title, author and bank names from one selected .SC2Map archive. |
| `map scan --root PATH` | Indexes selected map folders or archives without writing a cache. Repeat `--root` for multiple locations. |

Append `--json` for machine-readable output. Explicit signing context takes all three options `--author HANDLE --player HANDLE --bank-name NAME`. When omitted, the program infers context only from a canonical account/bank path, using the intended destination for writing. Edit and export re-sign when context is known unless `--no-resign` is supplied. With an unverifiable preserved signature, an actual write requires `--allow-stale-signature`.

Output creation is exclusive. The two in-place commands require `--in-place` and create a verified adjacent backup before changing the original. `--backup` selects an explicitly requested backup reason for the catalog. Dry-run returns the prepared change and signature status without creating any files. It does not reserve a destination filename. Treat retained recovery artifacts and uncertainty as reasons to inspect current files before retrying.

Adjacent snapshots use a UTC timestamp and a collision suffix when needed. The JSON sidecar stores the original basename, canonical signing context when known, timestamp, reason, byte length and digest. Restore requires the matching recorded sidecar and the current live-bank SHA-256. Listed snapshots start unverified in each invocation until checked.

Pass the preview's `after_sha256` or a verified backup entry's `sha256` as `--expected-backup-sha256` to apply the reviewed bytes. A mismatch returns `backup_changed` with exit status 5 before creating a reversal. In these commands, `LIVE_SHA` is the inspected live digest and `BACKUP_SHA` is the digest from the preview.

A snapshot whose length or digest differs from its sidecar returns `invalid_backup` (3), including a snapshot that has grown beyond its recorded length. Preview and apply refuse before creating a reversal or changing the live bank.

```sh
starbank backup restore sample.sc2bank sample_20260901_120000.sc2bank.bak \
  --expected-current-sha256 "$LIVE_SHA" --dry-run --json
starbank backup restore sample.sc2bank sample_20260901_120000.sc2bank.bak \
  --expected-current-sha256 "$LIVE_SHA" --expected-backup-sha256 "$BACKUP_SHA" --json
```

Restore reports the projected `diff` and the snapshot's `signature` at the live bank's inferred signing context. When the live bank cannot be parsed, `diff` is null and `comparison_diagnostic` gives the parse error. Recovery remains available from a verified, parseable snapshot. Restore copies the snapshot bytes exactly, including the stored signature.

In-place writes and restores check that native storage supports replacing the live bank before creating an adjacent backup. A dry-run can preview the bytes even when the target is read-only.

Native file reads and exclusive output creation are available on macOS and Linux. Windows supports exclusive outputs and adjacent backup snapshots with JSON sidecars in qualified local NTFS directories below the drive root. Occupied destinations are never replaced. In-place replacement and restore remain limited to supported local APFS storage; Windows and Linux return unsupported before creating a protective backup or changing the live bank.

## Map metadata

Map commands read bounded MPQ metadata from explicitly selected local files or folders. Results describe declarations in archive text and headers. Declared author names and bank references are metadata hints. Galaxy scripts are parsed as data. Both commands use read-only archive handles. Scans run with the cache disabled.

`map_inspect` reports `path`, `modified_unix_nanos` as an exact decimal string when available, `title`, `title_source`, `author`, `bank_names`, `has_script` and `declared_blizzard`. When metadata is unavailable, optional fields are null and the bank list can be empty. `map_scan` reports a list of the same records, typed issues and the `incomplete` flag. Partial scans with some successful archives return their records with exit 0. With only failures, a scan returns the first issue's nonzero status. Check `incomplete` before treating results as exhaustive.

## Versioned JSON

A command report has `schema_version`, `command` and `result` fields. Precondition and operation errors have `schema_version` and an `error` with a stable machine-readable `code`, a message and available diagnostic or recovery fields. Validation can produce a command report with a nonzero exit status. Check the exit status before consuming an intended result.

The `edit`, `sign` and `export` reports include `result.effect.kind` alongside the byte digests, projected diff and signature status.

| `effect.kind` | Planned effect |
|---|---|
| `preview_only` | Prepare the bank without a selected destination. |
| `create_new` | Create an exclusive copy at `destination`. |
| `replace_with_adjacent_backup` | Verify an adjacent backup before replacing the observed live bank. `effect.backup_policy` defaults to `automatic` and is `requested` when `--backup` is supplied. |
| `unchanged` | Skip an in-place write when the prepared bytes match the source. |

Dry-runs return `prepared` in `result.outcome` for each effect and leave the destination, source and backups untouched. An actual write still checks destination availability and storage support.

| Status | Meaning |
|---|---|
| 0 | Success, including a prepared dry-run. |
| 2 | Invalid invocation. |
| 3 | Invalid input or a resource limit was reached. |
| 4 | File or output I/O failure. |
| 5 | Input changed or the destination already exists. |
| 6 | Inspect before retrying. Publication may have occurred, or the command could not deliver its report after a write. |
| 7 | Unsupported format, storage capability or platform feature. |

For `discover`, a path that is neither a directory nor a regular `.SC2Bank` file returns `invalid_bank_selection` (3). A scan limit returns `input_limit` (3). A detected file or directory change during discovery returns `input_changed` (5). Missing or unreadable paths return `discovery_failed` (4). Unsupported automatic discovery returns `discovery_unavailable` (7).

The version 1 patch schema uses the exact byte digest reported by `inspect`. Locate a value by zero-based `section`, `key` and `value` positions in the ordered `contents` arrays for that digest. Lexemes are JSON strings.

For example, on a synthetic bank:

```sh
starbank inspect sample.sc2bank --json
starbank edit sample.sc2bank --patch edit.json --dry-run --output edited.sc2bank --json
```

An `edit.json` file looks like this after substituting the digest from the first command:

```json
{
  "schema_version": 1,
  "expected_sha256": "<64 hexadecimal characters>",
  "operations": [
    { "op": "set_value", "section": 0, "key": 0, "value": 0, "lexeme": "1,000,000" }
  ]
}
```

The schema also accepts structural operations. Every position refers to the original fingerprinted input, including after an earlier operation moves an occurrence. To refer to a newly added occurrence, inspect the next input and build a new patch with its fingerprint.

| Operation | Additional fields |
|---|---|
| `add_section` | `name` |
| `remove_section` | `section` |
| `rename_section` | `section`, `name` |
| `add_key` | `section`, `name` |
| `remove_key` | `section`, `key` |
| `rename_key` | `section`, `key`, `name` |
| `add_value` | `section`, `key`, `name`, `kind`, `lexeme` |
| `remove_value` | `section`, `key`, `value` |
| `rename_value` | `section`, `key`, `value`, `name` |
| `set_value_type` | `section`, `key`, `value`, `kind`, `lexeme` |

The maximum patch size is 1 MiB with at most 4,096 operations. Unknown patch fields, duplicate value edits and stale fingerprints are rejected before a write. A fingerprint mismatch returns exit 5 with `input_changed` even if the newly observed bank bytes no longer parse.

A `set_value`, `add_value` or `set_value_type` rejected for malformed integer or fixed-decimal input returns exit 3 and `error.code` of `invalid_edit`. The optional `error.edit_issue` includes `operation_index`, the zero-based position in the original `operations` array, and `code` of `invalid_integer` or `invalid_fixed`. This diagnostic applies to both dry-run and write attempts and omits the rejected lexeme. [WP-15](../../docs/work-packages.md#wp-15--cli-and-agent-skill) · [REQ-CLI-01](../../docs/REQUIREMENTS.md)
