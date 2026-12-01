# Headless verification of authorized SC2 fixtures

The private corpus runner tests copied banks and maps named in a local manifest.
Store the manifest and fixture files outside the checkout. Use only inputs
authorized for local verification, such as a capture from an owner-authored
test map with a dedicated test identity. The game capture and any later
in-game acceptance check happen separately.

Keep exact emitted bytes, the original bank basename and the original
signing context together. Changing a handle, name or payload can change the
signature. Record the acquisition or capture date and steps, authorizing
owner or permission reference, and the exact copied byte count and SHA-256.
For a documented game capture, also record the game build, platform, and map
revision. Derive expectations from independently read XML or archive
metadata, the authored map, the captured signature, or another independent
reference. A StarBank Reloaded run cannot supply its own expected results.
A synthetic or re-signed anonymized specimen remains synthetic. The
manifest declares provenance. The runner checks required fields and
fingerprints.

## Run

Build the adapters from the same revision using the pinned Rust and Node
versions and matching wasm-bindgen.

```sh
cargo build --locked --target-dir target -p starbank-cli --bin starbank
cargo build --locked --target-dir target -p starbank-editor --example parity_protocol
pnpm --filter starbank-web run wasm

node docs/verification/scripts/private-sc2-corpus.mjs /path/to/private/manifest.json \
  target/debug/examples/parity_protocol target/debug/starbank \
  apps/starbank-web/src/generated/starbank_wasm.js \
  apps/starbank-web/src/generated/starbank_wasm_bg.wasm
```

The runner opens only listed regular files beneath the manifest directory.
It refuses traversals out of that scope and paths that resolve through
aliases. The CLI receives a single listed input path per call. Map scans disable
indexing cache. Bank checks use only read-only commands. Signing context
and bank bytes pass through the native protocol checker’s standard input.
For CLI bank checks, the explicit signing context is supplied as local
process arguments. Child output stays in memory. The summary contains
case positions, fixed diagnostics, counts by declared origin and type,
and the number of passing CLI bank checks. It emits no input paths, names,
digests, account handles, map metadata or bank contents. A failure exits
with status 1.
The runner checks source hashes before and after successful cases.
There is no desktop window, game process, browser or network service.

## Manifest version 1

The manifest root has `schemaVersion: 1` and a nonempty `cases` array.
Each record provides `path`, `kind` (`bank` or `map`), exact
`byteLength`, lowercase `sha256`, `source` and `expected`.
Paths are relative to the manifest. The `source` object requires
`origin`, `capture`, `authorization` and `expectationSource`. The
nonempty `capture` records fixture preparation, acquisition, or capture
and exact-copy steps. Use the origin that matches the available evidence.

- `synthetic` covers authored, generated, and re-signed anonymized fixtures.
- `owner_file` covers an existing authorized owner-supplied local bank or
  map whose original game capture details are unavailable. Record how the
  owner provided it and how the verification copy was made. The runner
  counts these files separately from documented game captures.
- `game` covers documented captures with nonempty `gameBuild`, `platform`
  and `mapRevision` in addition to the shared source fields.

Keep sensitive values local.

Readable banks specify a complete `context` with `author`, `player`
and `bank_name`, or explicit `null` when checking without context.
Specify expected `encoding` (`utf-8`, `utf-16le` or `utf-16be`) and
`signatureStatus` (`unsigned`, `valid`, `invalid`, `malformed`,
`unsupported` or `missing_context`). The ordered `projection` nests
section, key and value arrays. In the synthetic format fixture
`ordinary.sc2bank`, the independent expectation is

```json
{
  "encoding": "utf-8",
  "signatureStatus": "unsigned",
  "projection": [
    ["Fixture", [
      ["Count", [["Value", "int", "9007199254740993"]]],
      ["Rate", [["Value", "fixed", "-0.1250"]]],
      ["Label", [["Value", "string", "A & B"]]]
    ]]
  ]
}
```

Names on sections or keys and kind or lexeme on values may be `null`
when absent. Preserve repeated names and original order. For an expected
parse refusal, use `{"openError":"invalid_document"}`. If an independent
expected signed output exists, give its exact lowercase `signedSha256`
along with the signing context.

The bank check opens the input, checks the expected projection, encoding
and signature state, exports without modification, and reparses the exact
exported bytes. An optional signed output must match its independent hash
and verify after reparse. It compares native and release WASM control
replies and byte attachments. When the manifest provides a complete signing
context, the runner also checks the CLI's ordered inspection projection,
source SHA-256 and signature status, or its typed parse refusal. For a valid
signature it runs `validate --require-signature` on the exact input. A bank
with `context: null` uses only the protocol checkers because the CLI may
infer a signing context from its path.

For accepted banks with explicit context, the runner also compares CLI
`export --no-resign --dry-run` against the byte-exact native/WASM export.
When an independent signed checksum is supplied, `sign --dry-run` must
agree with the proved signed digest and valid signature. Both receipts
must describe the expected preparation, effect and destination with no
backup or recovery publication. Export chooses an absent private sibling
but never grants permission to create it. Every bank case rechecks the
source digest, file identity, size, mode, modification/change timestamps
and bounded immediate-directory entries and identity in a `finally`
block, including adapter failure. At most 4,096 directory entries are
admitted. These checks detect observed side effects; they are not a
filesystem sandbox against an arbitrary executable. Private adapter output
and signing identities remain suppressed.

Maps specify an `expected` object with `exitStatus`, ordered
`issueCodes`, and `metadata`. Use `null` metadata for a rejected archive.
For example, the repository's synthetic `alpha.s2ma` expects

```json
{
  "exitStatus": 0,
  "issueCodes": [],
  "metadata": {
    "title": "Fixture Alpha",
    "titleSource": "script",
    "author": "Blizzard Entertainment",
    "bankNames": ["second", "shared"],
    "hasScript": true,
    "declaredBlizzard": true
  }
}
```

A map fixture can represent an authored `.SC2Map`, `.SC2Mod` or cached
`.s2ma`. Use independently observed archive members and source metadata
to prepare the expectations. The map check covers product metadata and
refusal behavior. Exact MPQ member extraction against StormLib and map
repair qualification require their own checks.

## Current evidence

The committed and documented scratch inputs are synthetic or source
references. The archived Go examples lack game capture provenance. Public
upstream issue excerpts and the contributor’s signed-bank totals do not
supply an authorized game corpus. On macOS 14.7.2 arm64 with Rust 1.100.0,
wasm-bindgen 0.2.129 and Node 24.10.0, the synthetic smoke passed six bank
and two map cases. Native and release WASM verification passed for signed, unsigned, malformed, UTF-8 and both
BOM-marked UTF-16 bank inputs. The map checks passed for a readable
`.s2ma` and a malformed archive. Six deliberate failures covered wrong context, a false hash,
a path outside scope, a symlink, missing game provenance and a metadata
mismatch. Their diagnostics remained redacted. Zero game banks and zero game maps were verified.

On November 27, 2026, the owner supplied an existing local Banks folder for
read-only compatibility verification. Two UTF-8 banks were copied into a
private temporary corpus outside the checkout. They contained 3,580 and
5,268 bytes, with 5 and 7 sections and 38 and 58 values respectively. Both
are recorded as `owner_file`; their original game build and capture steps
are unknown. No bank payloads, identities, filenames, checksums, or private
manifest were committed.

Python's standard-library XML parser independently supplied the ordered
projections. An independently assembled canonical byte stream and
`hashlib` SHA-1 matched both stored signatures using the original folder
and filename context. The pinned native and release WASM adapters agreed
on every projected value, exact unchanged export, and exact re-signed
output. The corpus runner also passed both explicit-context CLI inspection
and required-signature checks. This run used Rust 1.100.0, Node 24.22.3 and
wasm-bindgen 0.2.129 on macOS 14.7.2 arm64.

Separate CLI checks on the copies rejected a wrong context, produced no
files during signing and edit previews, created exclusive signed copies
identical to their inputs, and applied one grouped integer edit per bank.
An independent XML/SHA-1 check verified each edited result and its other
projected values. Headless Chromium 159.0.8154.6 displayed all 96 original
lexemes across Table and Raw view switches; the second import ran offline.
No screenshots were taken. Re-reading the original files confirmed their
bytes, size, file identity, mode, modification time and change time were
unchanged.

Read-only native discovery against the supplied author folder found exactly
the same two live banks and retained their account/player scope. CLI
required-signature validation also passed for both originals without
explicit context flags, using canonical path inference. Their bytes and
recorded metadata remained unchanged after these checks.

These bank results cover the two existing owner files. Broader game-version
coverage, documented game captures and game-side acceptance of edited files
for REQ-SIG-03 remain open.

### CLI preparation conformance controls

The expanded runner passed six synthetic banks and two synthetic maps on
macOS arm64 with Rust 1.100.0, Node 24.22.3 and wasm-bindgen 0.2.129. Fresh
locked native CLI/protocol builds and the unchanged release WASM engine
were used. The cases covered UTF-8 and both BOM-marked UTF-16 byte orders,
explicit/no context, valid/unsigned/malformed signatures, an XML refusal
and readable/refused archives. Five CLI bank checks included four exact
export previews and two signing previews. Thirteen injected rejection
controls failed as expected, including incorrect digests, effects and
destinations, an unexpected output, a transient sibling and changed source
metadata during a failed adapter call. Diagnostics remained redacted and
owned scratch fixtures were removed. No owner files were accessed for this
extension; the earlier two-bank evidence above has not been rerun with the
expanded receipt checks.

The committed POSIX integration regression needs the same four adapter
paths as the runner, without a private manifest:

```sh
node docs/verification/scripts/private-sc2-corpus.test.mjs \
  target/debug/examples/parity_protocol target/debug/starbank \
  apps/starbank-web/src/generated/starbank_wasm.js \
  apps/starbank-web/src/generated/starbank_wasm_bg.wasm
```

It passed all three synthetic encodings, three export/sign previews each,
and three durable fault controls for an incorrect digest, incorrect
effect and transient directory mutation before an adapter failure. It
checks fixed redacted diagnostics and removes its owned temporary tree.
The frontend CI job runs this case after building all three adapters;
this harness does not execute on Windows or access owner data.

### Existing local cache snapshots

On November 27, 2026, bounded read-only inspection of the standard local
Battle.net cache supplied four private exact copies, totalling 8,329,661
bytes. During acquisition and initial inspection, the originals retained
their SHA-256, file identity, size, mode, modification time and change time.
The copies stayed outside the checkout. Their original game build, capture procedure
and authorship are unknown; they are not authenticated game captures or an
owner-authored repair corpus. No input payloads, source filenames, original paths,
source digests or private selection manifest were committed. These checks ran
separately from the manifest runner above.

| Position | Bytes | Layout | Initial reader result | Corrected reader result |
| --- | ---: | --- | --- | --- |
| 1 | 2,595,098 | Offset-zero V4 | Readable | Exact member agreement |
| 2 | 1,855,977 | Offset-zero V4 | Readable | Exact member agreement |
| 3 | 2,857,667 | V4 with an extra sector-table word | Partial metadata with an invalid-entry issue | Exact member agreement |
| 4 | 1,020,919 | Declared user-data origin, V4 | Unsupported archive | Exact member agreement |

The reference was StormLib v9.40 at commit
`6bb1882bd00ddbc3729cac5dac0fda81a61e5514`, linked from the previously verified
arm64 artifact with SHA-256
`56f86391735e19a8678dbfda9d796a375e12db5d12d22a3dca5b1ac3b441c1d2`.
Scratch native readers opened generated copies in read-only mode and requested only
`MapScript.galaxy`, `Base.SC2Data\MapScript.galaxy` and `DocumentHeader`.
The comparisons capped archives at 32 MiB, members at 16 MiB and each reader
process at eight seconds. Three authored synthetic controls matched their
independent expected bytes before the private comparisons.

After reader fixes `c5f0482` and `6d7e7bf`, both implementations opened all four copies:
eight present members matched byte for byte and four absences agreed.
There were no remaining member mismatches or refused entries. The rebuilt
CLI also scanned each selected copy with caching disabled, returning one
map, no issues and `incomplete: false`. All private copies retained their
fingerprints and SHA-256 through the final checks. Extracted member payloads and metadata
stayed in local memory; emitted summaries contained only case positions,
fixed status categories and counts.

The initial sector-table regression failed with `InvalidEntry(MapScript)`.
After the correction, all 86 reader, index and CLI tests passed on macOS
arm64, along with warnings-denied Clippy, formatting, rustdoc and the
292-file source check. The
synthetic regressions cover declared origins, bounds, exact sector output
and continued append refusal for prefixed inputs and outputs.

```sh
cargo nextest run --locked -p starbank-mpq -p starbank-map-index -p starbank-cli --no-tests fail
cargo clippy --locked -p starbank-mpq -p starbank-map-index -p starbank-cli --all-targets -- -D warnings
cargo build --locked -p starbank-cli --bin starbank
target/debug/starbank --json map scan --root /path/to/selected-copy.s2ma
```

All eleven hosted CI jobs subsequently passed at `2fc26d6`. The synthetic
reader regressions ran in native CI; the private-copy comparisons above
ran locally and their inputs were not uploaded. [Hosted run](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46077188246)

This is local read-only compatibility evidence for REQ-MPQ-01. Controlled
map captures, broader layouts/codecs, original-component repair and SC2
Editor reopen remain unqualified. No game or editor was launched and no
archive repair or modification was performed. [Reader scope](../../crates/adapters/starbank-mpq/README.md) ·
[Pinned native artifact](../../crates/adapters/starbank-mpq-stormlib/verification/NATIVE_APPEND.md)

[Format fixtures](../../crates/formats/sc2bank/tests/fixtures/README.md) ·
[Map fixtures](../../crates/discovery/starbank-map-index/tests/fixtures/README.md) ·
[MPQ extraction and copy evidence](../../crates/adapters/starbank-mpq/verification/MAP_EXPORT.md)
