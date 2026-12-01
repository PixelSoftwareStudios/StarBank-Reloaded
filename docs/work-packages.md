# Implementation work packages

Read AGENTS and EES/EVS and record evidence per work package. Parallelizable after WP-02: format, resolver, archive spike, writer spike and UI shell in separate worktrees. Shared schemas and manifests belong to the integrator. Release parity requires every Required row or an explicit owner-approved exception.

## WP-01 — Archive and provenance

Depends on: none.

- [x] Reconcile the live inventory and manifest, verify the archived bytes and record the license blocker.
- [x] Verify REQ-MIG-01 with the archive move in `4119421` and the checks in [GO_INVENTORY.md](reference/GO_INVENTORY.md).
- [ ] Complete REQ-MIG-02 provenance review and obtain owner approval for the release license before publication.

## WP-02 — Workspace and risk spikes

Depends on: 01.

- [x] Verify the pinned toolchain, establish the Rust workspace and record the shared DTO contract and initial risk spikes. [Bootstrap evidence](verification/BOOTSTRAP.md)
- [x] Integrate Rust and frontend CI, the local source gate and the frontend bootstrap.
- [x] Pass the hosted source, wasm32 and frontend checks and the Linux and macOS jobs at `4143952`. [Hosted evidence](verification/IMPLEMENTATION.md#hosted-ci-at-4143952)
- [x] Run the pinned local Rust and frontend advisory checks and collect installed frontend dependency license inventories. [Dependency checks](verification/DEPENDENCIES.md)
- [x] Pass all 11 hosted CI jobs at `e4385da`, including the Linux arm64 desktop leg, both advisory checks and the previously failing Windows probes. [Hosted evidence](verification/IMPLEMENTATION.md#hosted-ci-at-e4385da)
- [x] Fix the pinned RFD GTK native-chooser reference leak and qualify repeated async picker teardown. [Checked backport](verification/DEPENDENCIES.md#gtk-native-chooser-reference-backport)
- [x] Release the separate GTK filename/list allocations while preserving existing UTF-8 path behavior; verify real-function ownership tests and installed dialog regressions on Linux x64 and arm64. [Ownership evidence](verification/DEPENDENCIES.md#gtk-filename-and-list-ownership)
- [x] Retire the RFD and GLib source forks after native dialog/application qualification; qualify maintained registry GTK/GLib on both Linux architectures with the coordinated Tauri update at `c6089bf`. Keep the existing CLI to avoid unrelated media bundling. [Upstream replacement](verification/DEPENDENCIES.md#qualified-upstream-replacement)
- [ ] Complete production dependency and capability qualification for REQ-ENG-01, REQ-ENG-02 and REQ-SCOPE-01. Verify later revisions in their own hosted runs.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-03 — Lossless format engine

Depends on: 02.

- [x] Implement bounded UTF-8 and BOM-marked UTF-16 parsing, lossless export, and native-byte-preserving value, structural and signature edits. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Check in and run the bounded lossless-format fuzz target. [Fuzz harness](../crates/formats/sc2bank/fuzz/README.md)
- [x] Run the structural-edit fuzz target across UTF-8 and both supported UTF-16 byte orders. [Fuzz harness](../crates/formats/sc2bank/fuzz/README.md)
- [ ] Qualify real SC2 inputs, confirm the observed encoding scope, and run sustained fuzzing for REQ-FMT-01, REQ-FMT-02, REQ-FMT-03 and REQ-FMT-04.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-04 — Signature and context

Depends on: 03.

- [x] Implement signature computation, verification and lossless in-memory re-signing for the intended destination context. Verify independent synthetic digests and native/WASM/CLI agreement. [Adapter parity](verification/ADAPTER_PARITY.md)
- [x] Wire automatic and explicit re-signing, including create-only signed copies of external banks. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Enable the browser's explicit in-memory Re-sign Bank action with the shared context form, read-only checking, exact revision guards and signature-only Undo/Redo; verify the real-WASM flow in headless Chromium. [Browser signing evidence](verification/IMPLEMENTATION.md#browser-explicit-in-memory-re-signing)
- [x] Verify the macOS native external-signing picker workflow on synthetic banks. [macOS evidence](verification/MACOS_EXTERNAL_SIGNING.md)
- [x] Verify the installed Linux x64 and arm64 synthetic external-signing case through real GTK choosers: independently expected 170-byte output, unchanged sources, retained dirty edit/Undo, settings opt-out and post-close file checks. All eleven CI jobs passed at `e739ed0`; intermittent chooser failures remain open below. [Linux evidence](verification/LINUX_EXTERNAL_SIGNING.md)
- [x] Verify one installed Linux malformed-author rejection and keyboard repair before signed-copy creation, preserving the active edit and source files. All eleven jobs passed at `da404e3`. [Rejection evidence](verification/LINUX_EXTERNAL_SIGNING.md#malformed-context-and-repair)
- [x] Verify installed Linux signing-form Cancel discards entered context, preserves the dirty editor and sources, and reopens an empty form before signing. All eleven jobs passed at `3208117`. [Cancellation evidence](verification/LINUX_EXTERNAL_SIGNING.md#cancellation-and-reopen)
- [x] Qualify ordinary source-chooser keyboard input on the pinned Linux X11 runners using isolated picker settings. Both installed architectures passed complete Slash and existing Ctrl+L paths at `e8034d8` and its unchanged-runtime follow-up; all thirteen jobs passed at `e8034d8`. Earlier guarded and failed cases remain recorded; portals, Wayland and other GTK versions remain unqualified. [Integrated evidence](verification/LINUX_EXTERNAL_SIGNING.md#integrated-ordinary-keyboard-picker-steps)
- [x] Match the stored signatures of two owner-supplied banks against independently calculated digests and native/WASM/CLI output. [Private corpus](verification/PRIVATE_SC2_CORPUS.md)
- [ ] Verify documented SC2-generated digests across a broader corpus and game acceptance of edited copies for REQ-SIG-01, REQ-SIG-02 and REQ-SIG-03.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-05 — Editor transactions and validation

Depends on: 03,04.

- [x] Implement stable IDs, exact numeric lexemes, atomic edits, structural edits, validated Raw replacement, history and opening-snapshot diff/revert in the shared engine.
- [x] Check structured value drafts without changing the document, using the same Rust normalization as committed edits. [Validation tests](../crates/domain/starbank-editor/tests/value_validation.rs)
- [ ] Implement and verify: REQ-EDIT-01, REQ-EDIT-02, REQ-EDIT-03, REQ-EDIT-04, REQ-EDIT-05, REQ-EDIT-06, REQ-EDIT-07.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-06 — Game profiles

Depends on: 05.

- [x] Implement versioned schema, compatible legacy migration, explicit identity matching and exact atomic dependent edits in the engine.
- [x] Wire Simple View and verify synthetic profile selection, dependent changes and one-step undo. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Allow first legacy YAML import to request a scoped manual-author retry; verify stale-scope refusal and unchanged bank bytes/revision. [Import evidence](verification/IMPLEMENTATION.md#first-legacy-profile-import-without-inferred-author)
- [ ] Qualify actual game profiles and their identity evidence.
- [x] Preserve valid legacy IDs and import spaced, Unicode and long profile filenames with Rust-generated IDs; verify strict supplied IDs, author retries and unchanged bank bytes/revision in native protocol and Chromium/WASM tests. [Filename evidence](verification/IMPLEMENTATION.md#legacy-profile-filenames)
- [ ] Implement and verify: REQ-PROF-01, REQ-PROF-02.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-07 — Safe persistence and backup

Depends on: 04,05.

- [x] Implement checked preparation, exclusive creation, verified local APFS replacement, backup snapshots and reversible restore policy.
- [x] Verify the APFS save, backup and restore paths with a synthetic bank. Exercise process termination and retained bytes around replacement. [Native storage evidence](../crates/platform/starbank-fs/verification/NATIVE_STORAGE.md)
- [x] Verify actual APFS process termination before and after backup-sidecar publication, catalog restart and a same-timestamp unique retry preserving prior evidence. [Backup interruption evidence](../crates/platform/starbank-fs/verification/NATIVE_STORAGE.md#backup-payload-and-sidecar-interruption)
- [x] Verify actual NTFS process termination after verified default backup payload and sidecar publication, fresh catalog observations and explicit same-timestamp unique creation preserving source/security/ADS and prior artifacts. Keep automatic recovery and in-flight failures separate. [NTFS pair interruption](../crates/platform/starbank-fs/verification/WINDOWS_CREATE_QUALIFICATION.md#default-backup-pair-process-interruption)
- [x] Exercise staging space exhaustion on disposable APFS and Linux tmpfs fixtures. Verify refusal before publication and preservation of existing bank bytes. [Storage fault evidence](../crates/platform/starbank-fs/verification/NATIVE_STORAGE.md)
- [x] Demonstrate actual hidden trusted-xattr invisibility and live-path metadata loss after visible-only exchange on hosted ext4 x64/ARM64, preserving the displaced original and keeping Linux overwrite disabled. [Hidden-metadata evidence](../crates/platform/starbank-fs/verification/NATIVE_REPLACEMENT_QUALIFICATION.md#hosted-hidden-metadata-negative-control)
- [x] Verify sibling and distinct-root create-only rename and collision refusal in the hosted Windows local NTFS probe. [Probe evidence](../crates/platform/starbank-fs/verification/WINDOWS_CREATE_QUALIFICATION.md#hosted-ntfs-probe)
- [x] Qualify the Windows local NTFS create-only transaction under a reduced token, including collisions, process interruption, real staging disk-full rejection and explicit verified retry. [Windows create evidence](../crates/platform/starbank-fs/verification/WINDOWS_CREATE_QUALIFICATION.md)
- [x] Verify Windows public CLI copy/adjacent-backup writes and native Save As, export and external-signing callbacks without launching dialogs. [Windows integration evidence](../crates/platform/starbank-fs/verification/WINDOWS_CREATE_QUALIFICATION.md#qualified-transaction-and-create-only-activation)
- [x] Qualify the guarded Windows adjacent desktop batch backup backend on actual NTFS: held source/root authority, opened output identity checks, verified pairs, source stream preservation, cancellation and stale-file/root refusal. Keep managed/history/restore/replacement gates separate. [Batch evidence](verification/IMPLEMENTATION.md#windows-adjacent-batch-activation)
- [x] Enable adjacent-only Windows backup history and verified copy export after six native NTFS filesystem/application cases pass. Verify the scoped controls with the Windows-labelled renderer; actual Windows picker interaction remains unverified. [History evidence](../crates/platform/starbank-fs/verification/WINDOWS_ADJACENT_HISTORY.md#native-qualification-and-activation)
- [x] Bind Windows active and inventory backup indicators to retained source/root authority and adjacent metadata-only reads, preserve bounded grouped scans and conservative unknown status, and qualify the exact native cases at `fccf0ee`. [Status evidence](../crates/platform/starbank-fs/verification/WINDOWS_ADJACENT_HISTORY.md#inventory-desktop-status-routing)
- [x] Qualify explicit Windows default-folder batch backups, combined adjacent/default history, reviewed copy export and metadata-only status on native NTFS; enable only that manual scope while keeping custom settings, automatic backup, retention, restore and overwrite gated. [Default-folder evidence](verification/IMPLEMENTATION.md#windows-default-folder-backup-integration)
- [x] Qualify test-only NTFS postcommit readback, the seeded metadata profile and owned process death before commit and after confirmed commit. Keep production Windows replacement disabled while concurrent metadata, recovery and backup integration remain open. [Transaction evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md)
- [x] Verify preopened DACL/attribute/EA writer refusals, post-lock DACL/EA open exclusion, and real seeded audit-SACL preservation across reduced-token commit/rollback using isolated observers. Keep broader metadata, recovery and product replacement gates separate. [Audit and actor evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#isolated-audit-sacl-preservation-experiment)
- [x] Qualify explicit private NTFS recovery-directory authority/reparse refusal and preexisting unnamed/ADS writer refusals without activating replacement or automatic recovery. [Recovery authority](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#explicit-recovery-directory-authority) · [Writer evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#preexisting-data-and-named-stream-writers)
- [x] Enforce bounded APFS/TxF save-model checks in hosted CI, including seven fault controls and the unconfirmed-commit external-race witness. Keep abstract model results separate from native filesystem and power-loss qualification. [Hosted model evidence](../crates/platform/starbank-fs/verification/save-backup-model/README.md#loopback-launcher--executed-2026-12-01)
- [x] Qualify observation-only sealed private recovery copies and writable-mapping transactional-open refusal on native NTFS. Keep evidence pinning, the replacement candidate and automatic recovery separate. [Sealed-copy evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#sealed-private-recovery-copies) · [Mapping-only evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#writable-mapping-without-the-original-file-handle)
- [x] Qualify ordinary WRITE/DELETE access and rename exclusion while recovery artifacts remain held, plus partial-acquisition cleanup. Keep preexisting mappings, privileged changes, metadata freezing and the failed transactional EA observation separate. [Native pin evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#held-recovery-evidence-handles)
- [x] Preserve the transacted EA query failure as a typed native negative witness and qualify explicit prewrite ordinary-bridge EA freshness/exclusion. Keep the original unsupported writer-only profile and unobserved security/ADS fields separate. [Typed failure](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#typed-ea-query-failure-witness) · [Bridge evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#explicit-prewrite-ordinary-bridge-ea-view)
- [x] Qualify paired prewrite writer/ordinary-bridge owner/group/DACL observations, controlled descriptor freshness and independently reduced `WRITE_DAC` actor exclusion. Keep privileged owner/group changes, SACL, stream composition and replacement separate. [Native security evidence](../crates/platform/starbank-fs/verification/WINDOWS_TRANSACTION_FEASIBILITY.md#paired-prewrite-security-views)
- [x] Qualify an isolated optional-TxF gateway with missing-export policy tests, actual dynamic API calls and normal/delay import-table controls in the inspected native executable. Keep reachable shipping imports and production activation separate. [Loader qualification](../crates/platform/starbank-fs/verification/windows-transaction-loader/README.md)
- [x] Verify installed Linux x64/arm64 real GTK Export Copy and Save As before queued navigation, with exact outputs and unchanged source banks. [Native chooser evidence](verification/IMPLEMENTATION.md#native-unsaved-dialog-response-compatibility)
- [x] Offer Windows create-only Save As before navigation/close with verified-checkpoint guards, native filesystem tests and Windows-labelled renderer checks. Actual Windows dialogs remain unverified. [Guarded Save As](verification/IMPLEMENTATION.md#windows-save-as-before-navigation-or-close)
- [ ] Qualify Windows replacement separately, Linux replacement with hidden metadata and physical power-loss recovery. [Native replacement evidence](../crates/platform/starbank-fs/verification/NATIVE_REPLACEMENT_QUALIFICATION.md)
- [ ] Implement and verify: REQ-SAVE-01, REQ-SAVE-02, REQ-BACKUP-01, REQ-BACKUP-02.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-08 — Native paths and bank inventory

Depends on: 02.

- [x] Implement prioritized candidates, Linux manual mode, scoped inventory and signing hints. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Verify installed Linux folder Cancel, nested loose-collection import and explicit Refresh, retaining the dirty editor and exact source bytes. All eleven jobs passed at `f67a74d`. [Manual collection evidence](verification/IMPLEMENTATION.md#installed-linux-manual-collection)
- [x] Verify installed Linux manual-collection persistence across a fresh process restart with shared config only: three restored banks, no automatic open, and a known bank opened clean with unchanged source bytes. All eleven jobs passed at `f2c42dd`. [Restart evidence](verification/IMPLEMENTATION.md#installed-linux-manual-collection-restart)
- [x] Verify installed Linux missing manual-root recovery after a synthetic directory rename: retain the explicit failure without automatic fallback, select the relocated three-bank collection through GTK, and preserve all bytes without opening a bank. All eleven jobs passed at `cdd0e26`. [Recovery evidence](verification/IMPLEMENTATION.md#installed-linux-missing-manual-collection-recovery)
- [ ] Verify real platform paths, player display names and UI integration for REQ-PATH-01, REQ-PATH-02 and REQ-MAP-01.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-09 — MPQ feasibility and adapter

Depends on: 02.

- [x] Implement bounded read-only metadata inspection for supported MPQ V1/V2/V4 layouts and test synthetic StormLib fixtures.
- [x] Exercise verified archival copies and explicit capability fallback with synthetic MPQ fixtures. [Copy qualification](../crates/adapters/starbank-mpq/verification/MAP_EXPORT.md)
- [x] Verify add-only classic V1 output against original hash slots, block records and packed bytes. [Verifier tests](../crates/adapters/starbank-mpq/tests/v1_append.rs)
- [x] Exercise opt-in macOS arm64 StormLib append and fuzz the pure verifier on synthetic fixtures. [Native append](../crates/adapters/starbank-mpq-stormlib/verification/NATIVE_APPEND.md) · [Fuzz run](../crates/adapters/starbank-mpq/fuzz/README.md)
- [x] Compare four private local cache copies with StormLib, including declared origins and padded sector tables: eight exact member matches and four agreed absences. Capture provenance remains unknown. [Local cache evidence](verification/PRIVATE_SC2_CORPUS.md#existing-local-cache-snapshots)
- [ ] Qualify authorized SC2 archives, exact original components and SC2 Editor repair and reopen.
- [ ] Implement and verify: REQ-MPQ-01, REQ-MPQ-02.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-10 — Map indexing and cache

Depends on: 08,09.

- [x] Implement bounded and cancellable metadata indexing, incremental cache and ambiguity-preserving association. Verify synthetic archives and cache failures.
- [x] Connect map selection, filters, metadata, progress and generation-scoped cancellation to the native application. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Verify unchanged-cache reuse on the four private copies in a headless macOS scan: identical records, four warm hits and unchanged inputs. [Cache observation](verification/PERFORMANCE_BASELINE.md#four-private-cache-copies)
- [x] Verify external-thread cancellation at the first real synthetic-archive progress handoff, retained published cache/authority and a next generation resisting late cancellation on macOS. [Handoff evidence](verification/IMPLEMENTATION.md#background-inventory-cancellation-handoff)
- [ ] Test real cache layouts and live cancellation across platforms.
- [ ] Implement and verify: REQ-MAP-02, REQ-MAP-03.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-11 — Shared UI shell

Depends on: 02,08.

- [x] Implement and browser-check the resizable map list, search, filters, selection and Quick Options using synthetic inventory. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Wire discovery, settings, breadcrumbs, menus, map metadata and bank choice. Verify responsive behavior and editor shortcuts. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Verify installed Linux sidebar keyboard resizing through 20%, 50% and 48%, with focused ARIA values and actual geometry agreeing. All eleven jobs passed at `da3737e`. [Sidebar evidence](verification/IMPLEMENTATION.md#installed-linux-sidebar-keyboard-layout-across-restart)
- [x] Verify installed Linux mouse-pointer capture, held 40% preview, release and Settings acknowledgement from 48%, then restore 40% before Settings in a fresh process. All eleven jobs passed at `56e6a3c`. [Pointer evidence](verification/IMPLEMENTATION.md#installed-linux-sidebar-pointer-layout-across-restart)
- [x] Verify installed Linux x64/ARM64 540px/1100px layout, breadcrumb native keyboard scroll/tail visibility, pinned actions and restored editor/source state at `4057109`. [Header and layout evidence](verification/IMPLEMENTATION.md#installed-header-navigation-at-4057109)
- [ ] Verify the remaining native visual and accessibility cases for REQ-UI-01, REQ-UI-02, REQ-UI-03 and REQ-UI-04.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-12 — Live editor UI

Depends on: 05,06,07,10,11.

- [x] Implement controlled Table and CodeMirror Raw views, same-value bulk editing, draft safeguards and callback-driven file actions.
- [x] Bind live Table, Raw, and Simple View and qualify the supported local save, backup and restore flows with synthetic banks. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Preserve numeric pointer selections when entering exact values and provide bounded, advisory Raw syntax hints. Verify both in all three headless browser engines. [Editor evidence](verification/IMPLEMENTATION.md#req-ui-06-editor-input-follow-ups)
- [x] Verify installed Linux Raw keyboard editing, native rejection, repair, Apply and Undo while preserving queued files and source bytes. [Raw evidence](verification/IMPLEMENTATION.md#installed-linux-raw-editing)
- [x] Verify installed Linux unapplied-draft close protection, cancelled/verified Save As on close and independent exact X11 clipboard readback under Xvfb. [Native evidence](verification/IMPLEMENTATION.md#native-unsaved-dialog-response-compatibility)
- [x] Verify installed Linux Table/Raw native accessibility roles, names, focus, editability, line modes and exact text on x64 and arm64. [Native accessibility](verification/DEPENDENCIES.md#linux-accessibility-test-tools)
- [x] Verify installed Linux Save menu order, keyboard navigation, Escape focus return and outside dismissal. [Native menu evidence](verification/IMPLEMENTATION.md#linux-clipboard-text-preservation)
- [x] Verify installed Linux Tools menu order, disabled-item skipping, Escape trigger focus and outside dismissal retaining Table tab focus, without activating actions. [Native Tools evidence](verification/IMPLEMENTATION.md#linux-clipboard-text-preservation)
- [x] Verify exact X11 `UTF8_STRING` and `text/plain;charset=utf-8` clipboard text from an edited UTF-16LE bank with BOM, CRLF and Unicode. [Clipboard evidence](verification/IMPLEMENTATION.md#linux-clipboard-text-preservation)
- [x] Verify installed Linux x64/ARM64 native traversal to Tools, Settings and Open in Folder, exact keyboard/hover tooltips, viewport placement and dismissal without action activation at `4057109`. [Header evidence](verification/IMPLEMENTATION.md#installed-header-navigation-at-4057109)
- [x] Verify Chromium-emulated web touch Save-menu placement/outside dismissal and Settings/More navigation retaining exact dirty bank and Raw draft state at 390×640. Native Tools and physical touch remain open. [Touch evidence](verification/IMPLEMENTATION.md#emulated-web-touch-menus)
- [x] Verify desktop Tools touch emulation at 390×640 with bounded placement, disabled-action explanation, outside dismissal and exact dirty editor/IPC preservation. Native and physical touch remain open. [Desktop touch evidence](verification/IMPLEMENTATION.md#emulated-desktop-tools-touch-menu)
- [ ] Complete the installed native platform and assistive technology matrix. Keep writes scoped to qualified storage.
- [ ] Complete installed native and assistive-technology acceptance for REQ-UI-05, REQ-UI-06, REQ-UI-07 and REQ-UI-08.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-13 — Settings and platform integration

Depends on: 11,12.

- [x] Implement versioned browser preferences, legacy decoding and the shared settings page. Preserve in-flight drafts across settings navigation.
- [x] Persist native preferences and authorized roots. Share account selection, appearance, automatic backup policy and platform capability information in Settings. Add explicit map-index rebuild. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Configure a managed backup folder and persist a retention count with a read-only review of older backups. Keep access to earlier managed folders. [Implementation evidence](verification/IMPLEMENTATION.md)
- [x] Verify the installed Linux auto re-sign preference survives a fresh process restart and controls exact unsigned Save As output. [Restart evidence](verification/IMPLEMENTATION.md#installed-linux-preference-restart)
- [x] Verify installed Linux Use auto-detect clears the recovered manual override and a fresh process retains the exact rootless manual-required state with unchanged fixture bytes. All eleven jobs passed at `6138424`. [Override-clear evidence](verification/IMPLEMENTATION.md#installed-linux-manual-override-clearing-across-restart)
- [x] Verify installed Linux welcome-view Dark theme and Comfortable density through real Settings controls and restore both before Settings in a fresh process sharing only config. All eleven jobs passed at `b6e960c`. [Appearance restart](verification/IMPLEMENTATION.md#installed-linux-welcome-appearance-across-restart)
- [x] Verify installed Linux Light/System/Dark welcome palettes through real controls: distinct Light/Dark backgrounds and System matching the preference observed in the same snapshot. All eleven jobs passed at `7ba66c7`; both OS preference branches and live OS changes are not implied. [Palette evidence](verification/IMPLEMENTATION.md#installed-linux-welcome-palette-selection)
- [x] Verify a fresh installed Linux process applies the saved 48% sidebar before Settings, with Dark/Comfortable retained and no repeated resize. All eleven jobs passed at `da3737e`. [Sidebar restart](verification/IMPLEMENTATION.md#installed-linux-sidebar-keyboard-layout-across-restart)
- [x] Preserve rapid Settings width increments through pending native replies and restore the refreshed value on failure. The focused held-reply regression passed in three headless browser engines at `7ce7b6a`. [Slider evidence](verification/IMPLEMENTATION.md#settings-slider-input-during-pending-saves)
- [x] Preserve rapid visibility-filter reversals across Quick Options and Settings, including older replies, independent pending filters and failure read-back. Focused regressions passed in three headless engines at `be1ed19`. [Filter evidence](verification/IMPLEMENTATION.md#map-visibility-filters-during-pending-saves)
- [x] Preserve rapid presentation-checkbox reversals through older settings replies and restore confirmed values after failure. Three controls passed focused regressions in three headless engines at `0fa7fc4`. [Presentation evidence](verification/IMPLEMENTATION.md#presentation-checkbox-input-during-pending-saves)
- [x] Verify installed Linux real Normal→Small→Large text-size controls and exact computed typography, with Large restored before Settings in a fresh process. Both installed Linux steps passed at `48b4b0f` in the 16px browser-default profile; the full matrix was pending. [Text-size restart](verification/IMPLEMENTATION.md#installed-linux-text-size-across-restart)
- [x] Verify installed Linux Theme selection by keyboard typeahead and a fresh, process-local GTK dark preference: System matches Dark, differs from Light and restores its original palette. Both installed Linux steps passed; live OS transitions remain separate acceptance work. [Theme evidence](verification/IMPLEMENTATION.md#installed-linux-theme-keyboard-selection-and-system-dark-preference)
- [ ] Complete installed native picker and platform acceptance for REQ-UI-09.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-14 — StarBank Web

Depends on: 03,04,05,06,11,12.

- [x] Wire the browser to the shared WASM engine and verify offline local editing, guarded switching, copy fallback and downloads in Chromium, Firefox and WebKit.
- [x] Verify live profile and structural editing controls and exact opening backups across the supported browser engines. [Browser write qualification](verification/BROWSER_WRITES.md)
- [x] Ship static editor and worker response headers and verify local static hosting at a nested path in the browser matrix. [Implementation evidence](verification/IMPLEMENTATION.md)
- [ ] Verify the static hosted build. Reassess writable handles if browsers expose the needed conflict and recovery guarantees.
- [ ] Qualify the hosted static deployment for REQ-WEB-01 and REQ-WEB-02; preserve the recorded three-engine local evidence.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-15 — CLI and agent skill

Depends on: 05,07,08.

- [x] Implement typed local bank commands, versioned JSON, exact patch selectors, dry-run, guarded effects, backup and restore, and the CLI skill.
- [x] Implement read-only map inspection and qualify the local CLI on macOS and Linux. [CLI guide](../apps/starbank-cli/README.md)
- [x] Compare native protocol, release WASM, and CLI output on the same three synthetic encodings, including exact signing and dry-run behavior. [Adapter parity](verification/ADAPTER_PARITY.md)
- [x] Verify Windows CLI reads and no-write preparation on synthetic UTF-8, UTF-16LE and UTF-16BE banks. [Hosted qualification](verification/IMPLEMENTATION.md#headless-follow-up-qualification)
- [x] Expose typed dry-run storage effects and verify no-write previews in all four native core jobs. [Effect plans](verification/IMPLEMENTATION.md#hosted-dry-run-and-native-layout-checks-at-949daae)
- [ ] Complete cross-adapter conformance on authorized game data.
- [ ] Implement and verify: REQ-CLI-01.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-16 — Distribution and associations

Depends on: 12,13,14,15.

- [x] Build and launch the Tauri host on macOS and link the tested Linux arm64 executable.
- [x] Verify the local unsigned macOS disk image and the Debian arm64 package and its install, launch and purge flow. [Distribution evidence](verification/DISTRIBUTION.md)
- [x] Verify the unsigned Windows x64 NSIS installer, per-user Open With registration, and silent uninstall with a synthetic bank. [Hosted installer evidence](verification/DISTRIBUTION.md#windows-x64-nsis)
- [x] Build and inspect unsigned macOS arm64 and Linux x64/arm64 packages in CI; verify four synthetic Windows settings/backup/recovery sentinels survive silent install/uninstall. [Package qualification](verification/DISTRIBUTION.md#continuous-headless-package-qualification)
- [x] Install the verified Noble x64/arm64 Debian packages, run the real editor and GTK dialogs headlessly from the installed binary, and verify owned purge. [Installed Linux qualification](verification/DISTRIBUTION.md#continuous-headless-package-qualification)
- [x] Qualify the dormant Windows running-instance transport with five headless native probes. [Windows transport evidence](../crates/platform/starbank-instance/verification/WINDOWS_INSTANCE.md#hosted-native-qualification)
- [x] Wire Windows launch delivery into the guarded app queue and verify it with a real pipe and a windowless Tauri runtime. [Native app integration](../crates/platform/starbank-instance/verification/WINDOWS_INSTANCE.md#desktop-integration)
- [x] Qualify exact-DEB dependency retrieval on fresh pinned Ubuntu 24.04 x64/arm64 containers: offline missing-dependency refusal, independent APT resolution, payload/loader checks and owned container-package purge. Both steps passed at `9b403fd`; the full matrix was pending. [Minimal Ubuntu evidence](verification/DISTRIBUTION.md#minimal-ubuntu-debian-dependency-qualification)
- [x] Verify the optimized unsigned macOS app payload locally on macOS 14 arm64 and in hosted macOS 15 arm64 CI at `16d647c`, without launching the app. Signing and installed open flows remain separate. [Release evidence](verification/DISTRIBUTION.md#local-optimized-macos-app-at-16d647c)
- [x] Verify the unsigned Windows release NSIS installer with exact executable and synthetic-default/data preservation checks. The selected release job passed at `2feeb3e`; macOS release packaging and the full run remained pending. [Release package evidence](verification/DISTRIBUTION.md#unsigned-release-package-ci)
- [x] Verify Linux MIME candidates, exact GIO file arguments and preserved explicit defaults in private XDG directories, using ordinary and optimized Debian payloads on both architectures at `cb23934`. Installed file-manager delivery remains separate. [Association scope](verification/DISTRIBUTION.md#optional-linux-file-association)
- [ ] Verify signed packages, Windows Explorer Open With visibility and open flows, installed macOS open flows, and release licensing.
- [ ] Implement and verify: REQ-DIST-01.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-17 — Verification and performance gate

Depends on: 03–16.

- [x] Record a repeatable Chromium startup and interaction baseline and run the bounded XML sanitizer and Miri checks. [Browser timing](verification/BROWSER_PERFORMANCE.md) · [Miri evidence](../crates/formats/sc2bank/verification/MIRI.md)
- [x] Measure macOS app-host startup and resources, and check the bounded save-and-restore model. [macOS timing](../apps/starbank-desktop/verification/native-performance/NATIVE_PERFORMANCE.md) · [Save and backup model](../crates/platform/starbank-fs/verification/save-backup-model/README.md)
- [x] Execute the optimized Linux x64/arm64 desktop resource gate with compiler receipts and exact package-to-installed-executable identity: fifteen trials per architecture, process-group accounting, byte preservation and owned cleanup. All thirteen jobs passed at `4528217`; real-workload budgets and other-platform helper accounting remain open. [Release results](../apps/starbank-desktop/verification/native-performance/NATIVE_PERFORMANCE.md#installed-linux-release-results-at-4528217)
- [ ] Ongoing from first WP; report actual tests, fault injection, corpus parity, measured budgets and formal coverage.
- [ ] Implement and verify: REQ-PERF-01, REQ-QA-01.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).

## WP-18 — Deferred scope

Depends on: core release.

- [ ] Only with explicit priority/approval; do not block initial product.
- [ ] Implement and verify: REQ-LATER-01, REQ-LATER-02, REQ-LATER-03.
- [ ] Add crate-local tests/appropriate verification, run applicable gates, record commands, unresolved issues and atomic Conventional Commit(s).
