# Shared engine boundary

The editor owns portable commands, projections and diagnostics. Tauri and the WASM worker use the same Rust DTOs. The React client validates their shapes with Valibot. The CLI uses the same editor services and serializes versioned command results.

## Requests and revisions

A request carries `schema_version: 1`, a bounded correlation ID and an adjacently tagged `kind` and `payload` command. Session operations also carry the document ID and expected revision. Open and capability queries precede document creation. Reject unknown command variants, request fields and unsupported versions before mutation. Responses echo a valid correlation ID and include the observed revision when the request addressed an open session. Older clients can ignore additive response fields.

The editor advances a checked revision counter when canonical state changes. Revisions cross JSON as canonical unsigned decimal strings. The client compares equality and obtains the next revision from the editor. Bank value lexemes are also strings, preserving leading zeroes, decimal scale and values beyond the JavaScript safe integer range. The Rust engine validates bank types and interprets numeric syntax.

Section, key and value IDs identify occurrences within a document. Sorting or renaming retains these IDs. If replacing Raw XML makes identity ambiguous, send a fresh projection and invalidate the affected IDs. Ignore late responses from the previously selected document. A stale revision returns a typed error and a fresh projection can be requested. Correlation IDs route replies. Revision checks and single-use prepared operations guard mutations.

Opening bytes, the current document and the last verified saved bytes are separate. Save acknowledgements identify the prepared revision and operation. A successful acknowledgement updates only the corresponding saved checkpoint and leaves later edits dirty. Copy and dry-run leave the saved checkpoint and filesystem untouched.

## File and platform access

The engine opens owned bytes and prepares validated output. Each platform adapter owns file access, authorization and capabilities. Native adapters retain `PathBuf` and `OsString` and issue scoped opaque IDs to the client. Display paths are presentation labels. Tauri commands must bind issued IDs to the owning window or document and enforce authorization on each operation. Register explicit app command permissions for the local editor window. [Tauri capabilities](https://v2.tauri.app/security/capabilities/)

Browser file inputs and drop provide readable bytes. Export as a download is the baseline. Optional in-place saving requires a supported writable handle, a current user grant and a fresh content check. The CLI takes OS-native paths from command arguments. Durable patch files identify occurrences within an expected base fingerprint. Session occurrence IDs expire when the document closes. [Browser file-handle permissions](https://wicg.github.io/file-system-access/#local-file-system-permissions)

Tauri uses typed Serde control messages. The initial WASM worker sends JSON control messages and transfers bounded byte buffers separately. This avoids coercing file bytes into text and allows the Rust JSON decoder to reject unpaired surrogates in string fields. Product bounds cover file size, command operations and worker queues. [Tauri command transport](https://v2.tauri.app/develop/calling-rust/) · [wasm-bindgen data transport](https://wasm-bindgen.github.io/wasm-bindgen/reference/arbitrary-data-with-serde.html)

## XML text and file bytes

The v1 commands `raw`, `opening_raw` and `prepare` carry exact file bytes. `opening_raw` returns the immutable bytes captured when the bank was opened for a local backup. The additive v1 command `raw_text` carries the decoded XML in a UTF-8 attachment, with `source_encoding` reporting `utf-8`, `utf-16le` or `utf-16be`. `replace_raw_text` accepts a UTF-8 text attachment and retains the active bank's native encoding. `replace_raw` is for exact binary input in the existing encoding. Both replacement commands reject invalid XML or an incompatible declaration before advancing the revision.

Copy XML interprets the prepared file attachment as text using its byte-order mark. Saving and exporting use those bytes directly. A recovery download can re-encode the last accepted raw projection in its reported source encoding.

## Opening diff and targeted revert

Each diff row reports `can_revert`, an engine-owned boolean describing whether its opening occurrence has a justified targeted-revert plan in the current revision. Added occurrences report false. A removed occurrence is available only when its Raw identity origin is unchanged, its enclosing key/section still has a matching identity (or the section uses the unchanged root origin), and a safe native-byte insertion anchor and byte allowance exist. The UI uses this field to offer the existing `revert {kind, id}` command; it does not match names or infer XML insertion rules.

Restoring a deleted value, key or section inserts its exact opening subtree bytes and restores the opening occurrence IDs while retaining unrelated current bytes. Insertion follows surviving original sibling identities, falling back to the current parent's parsed child boundary. Existing surrounding whitespace is retained, so the parent may remain changed even when the restored subtree is exact. Reparse and all format/aggregate limits remain authoritative before one undoable commit. `can_revert` is a projection for its observed revision, not a promise that a later request or an oversized candidate will succeed. Raw replacements invalidate correspondence; reset remains the separate whole-opening-snapshot operation.

## Acceptance cases

| Concern | Check |
|---|---|
| Transport parity | Compare native, WASM and CLI projections of identical synthetic bytes, including ordered duplicate names, exact values, signature status and diagnostics. |
| Version and numbers | Reject unknown versions, operations and request fields, numeric JSON revisions and lexemes, malformed or overflowing revisions and invalid Unicode. Preserve `9007199254740993.50` exactly. |
| Stale requests | Apply at revision R, then replay R and assert that state stays at the new revision. Change document during a read and drop the late reply. |
| Save acknowledgement | Prepare R and edit to R+1 before completion. Verify that the new edit stays dirty and a replayed acknowledgement cannot mutate state. |
| Authorization | Reject cross-window or expired handles, exercise denied browser permissions, and operate on native paths whose display form loses bytes. |
| Limits | Reject excess bytes, operation counts and queue depth. Verify worker byte transfer, stale-result suppression and worker-init failure. |
