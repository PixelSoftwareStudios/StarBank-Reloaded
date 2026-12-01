# Linux external signing verification

This page records the installed Linux GTK acceptance fixture for REQ-SIG-02, REQ-SIG-03,
REQ-SAVE-01/02 and REQ-EDIT-07. External signing is the fifth fresh WebDriver session in
the [native WebView
harness](../../apps/starbank-desktop/verification/linux-native-webview.mjs). It follows
editing/export/navigation, unapplied-draft close, Save As on close, and Unicode
clipboard sessions. Earlier qualified workflows retain their recorded scope in the
[implementation
evidence](IMPLEMENTATION.md#native-unsaved-dialog-response-compatibility).

The fixture runs the verified Debian package's `/usr/bin/starbank-desktop` on ephemeral
Ubuntu x64 and arm64 runners. Xvfb owns the display, a private D-Bus session supplies
accessibility services, and each session redirects config/cache/data into its own
temporary directory. `GTK_USE_PORTAL=0` selects the GTK fallback;
`G_DEBUG=fatal-criticals` makes a GTK critical fail the run. Rust 1.100.0, Node 24.22.3
and pnpm 12.23.0 match the project pins. [CI workflow](../../.github/workflows/ci.yml)

## Independent synthetic vector

The input is UTF-8 without a BOM. The two `\r\n` sequences below represent literal CRLF bytes; `000123` retains its leading zeroes.

```text
<Bank version="1">\r\n<Section name="Wallet"><Key name="Credits"><Value int="000123"/></Key></Section>\r\n</Bank>
```

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| `Foreign.SC2Bank` | 109 | `6d440abe3637eeefee843391ad4a7c3721c4632a6124d0f99e44b8a414a36086` |
| `Foreign signed.sc2bank` | 170 | `8d30fd0e25e887c5ef73325df14759da460c2bb5173a08e853ba23e527ed73f9` |

| Form field | Exact value |
| --- | --- |
| Map author handle | `1-S2-1-9911` |
| Player handle | `1-S2-1-9922` |
| Bank name without extension | `DigestBank` |

The expected signature is `89FC4F469AFCE71ADBFA9232810AB818EAF35D74`. The fixed vector comes from the [independent Python calculation recorded for macOS](MACOS_EXTERNAL_SIGNING.md): SHA-1 over the concatenated ASCII strings `1-S2-1-9911`, `1-S2-1-9922`, `DigestBank`, `Wallet`, `Credits`, `Value`, `int` and `000123`. The expected output inserts exactly `<Signature value="89FC4F469AFCE71ADBFA9232810AB818EAF35D74"/>` immediately before `</Bank>`.

The Linux harness asserts both fixed SHA-256 values before the workflow and compares the output against all 170 expected bytes. Its expected signature and output bytes are constants independent of the product's signing reply. The original foreign file must remain byte exact. These are synthetic context values and an unsigned fixture; in-game acceptance remains separate.

## Fifth-session acceptance assertions

Only `Current.SC2Bank` is passed through startup arguments. The foreign file is created exclusively after the session begins, so the fixture does not queue it as another bank to open. Through actual Settings controls, the harness turns automatic re-sign off, edits the current bank's Gold from `001` to `1234`, and applies the edit. Table View displays `1,234`, reports unsaved changes in one section, has no unapplied draft and offers enabled Undo.

The [external-signing driver](../../apps/starbank-desktop/verification/linux-external-signing.mjs) requires:

1. Tools → Re-sign external bank… opens the actual GTK `Open Bank` chooser. The uniquely titled chooser receives focus. A slash shortcut opens Location; the [native AT-SPI observer](../../apps/starbank-desktop/verification/linux-accessibility.c) requires exact `/` text in the focused, editable, enabled single-line Location entry before the remaining absolute fixture path is typed. It then requires the complete exact path and checks chooser focus again before Return.
2. The signing form identifies `Foreign.SC2Bank · Unsigned`, starts with all three context fields empty, accepts the exact context above, and reports no stored signature after Check signature. The current bank's name, displayed edited value and dirty status remain visible, no foreign open request appears, both source files are unchanged, and the destination is absent. While the modal keeps the editor busy, its table value can be a read-only span instead of an input.
3. Save signed copy… opens the real GTK `Save Signed Bank Copy` chooser at a destination checked to be absent. The product reports the verified signed-copy result and closes its signing form. The harness requires both native chooser X windows, including hidden windows, to have disappeared, then checks the exact signed output and both unchanged sources.
4. After the modal closes, the current bank must again have its editable Table value `1,234`, the same applied dirty edit, enabled Undo, no draft and no queued foreign bank. Settings still shows automatic re-sign disabled. Returning to the editor preserves that state.
5. Native window close followed by explicit Discard closes the main window. Both original sources and the signed output are checked again after close. WebDriver session deletion, owned process-group shutdown and temporary-directory cleanup are bounded; cleanup errors fail the harness. The installed-package job separately checks owned package purge and executable/launcher absence.

These are the acceptance assertions, with executed scope recorded below. The source Location path is typed directly and verified through native accessibility; that path does not by itself prove that the chooser's visible file-list filter accepts every bank-extension casing.

## Hosted attempts

| Revision / run | Scoped outcome |
| --- | --- |
| `0295e4f` / [46116730166](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46116730166) | Both architectures completed the first four sessions. The fifth source-chooser attempt hit a fatal `gtk_widget_event` / `WIDGET_REALIZED_FOR_EVENT` critical. This run lacked the later fine-grained path-entry instrumentation; no signing form or output was qualified. Owned package purge passed. |
| `1b83b88` / [46117529663](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46117529663) | Both source choosers received focus, then the combined Ctrl+L / Ctrl+A sequence hit a fatal critical before path typing or Return. No signing form was observed. Owned package purge passed. |
| `e1bd1ec` / [46119888858](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46119888858) | On x64, SIGTRAP followed the fatal GTK critical; the captured stack included `gtk_widget_event` and `gtk_window_propagate_key_event`. On arm64, typing and Return completed, but the chooser stayed open and the signing form did not appear before timeout. Owned package purge passed on both architectures. These observations do not establish the source of the GTK failure. |
| `a51a535` / [46121524421](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46121524421) | Both architectures passed exact native Location observations for slash and the full path, reached the unsigned signing form, released the source chooser, entered context and observed the no-stored-signature result. The subsequent active-editor fixture assertion failed while the modal kept the editor busy. The current bank still showed dirty status. Save signed copy, output-byte verification and post-close preservation were not reached. Owned package purge passed on both architectures. |
| `1c77fa1` / [46122470158](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46122470158) | This documentation-only repeat of the successful `e739ed0` driver hit the fatal GTK critical on both architectures during the first slash, before any native Location match or signing form. Both named GTK filter tests and owned package purges passed. This contradicts any claim that the ordinary source-chooser timing was fixed. |

The `a51a535` assertion read only the editable Gold input. Source inspection shows that the external-signing promise keeps the editor busy throughout the modal; when Gold loses focus, the table renders its value as a read-only span. A missing input under that condition does not establish loss of the active edit. The successor `e739ed0b219bcd1f340d26c1426ce16e93b140b7` checks the unique Gold row's input or sole displayed span during the modal. After the modal closes, the original strict editable-input and enabled-Undo checks still apply.

All eleven jobs passed in [successor run 46122005467](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46122005467). The real Linux WebView step completed successfully on both x64 and arm64. This executed the full fifth-session assertions above: native source and destination selection, unsigned checking, exact signed-copy bytes, unchanged sources, retained active dirty edit and enabled Undo after the modal, persisted opt-out and post-close file checks. Both dedicated GTK filter tests, complete resource runs, owned helper removals and package purges also passed. This scoped pass does not resolve the intermittent source-chooser failure observed in the preceding run.

## Separate Open-filter follow-up

`e09a755` changes the Linux bank Open filter's extension patterns and adds an ignored test of GTK's actual `FileFilter` predicate over all ASCII casings of `.SC2Bank`, with non-bank controls. Its dedicated Xvfb CI step is separate from direct path entry in the fifth session. [Filter implementation and predicate test](../../apps/starbank-desktop/src-tauri/src/selection.rs) · [CI selection](../../.github/workflows/ci.yml)

In run 46121814070, the named GTK predicate test executed and passed on both architectures: one test, zero failures and zero ignored on each. The test covers all 64 ASCII spellings and six excluded filenames using GTK's actual predicate. This qualifies that filter behavior in the tested GTK environment. [x64 job 140907770256](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46121814070/job/140907770256) · [arm64 job 140907770303](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46121814070/job/140907770303)

The separate fifth-session source choosers hit the fatal GTK critical at the first slash after focus on both architectures, before any native Location match. No path, signing form or signed output was qualified in those attempts; owned package purge passed. The earlier successful slash observations at `a51a535` do not establish a stable chooser workflow.

A successful direct-path selection must not be recorded as file-list filter coverage. Portal dialogs, other GTK versions and in-game acceptance remain outside this qualification.

## Mapped-entry diagnostic follow-up

The `cc57b12` driver separates Slash keydown from keyup. Between them, the native probe requires the exact `/` in an entry that is focused, visible and showing. It retains the existing editability, line-mode, exact-text and deadline checks. Keyup is attempted even if submission or observation fails; both errors are retained if release also fails. A second exact observation and X focus check precede path typing. Other chooser drivers and fatal-critical handling are unchanged.

This adds a mapping precondition and stage evidence without a fixed delay. The earlier `e739ed0` pass used a combined key press/release and did not require the new visibility states. Results from that pass do not qualify the stronger observer or the timing of the split-key diagnostic.

All eleven jobs passed at `cc57b12` and its documentation-only repeat `dd9b46f`. On both architectures in both runs, logs confirmed exact Location text before and after key release, including the mapped-entry observation before release, and the complete signed-copy workflow passed. Each run also passed both named GTK filter tests, native tests, resource measurements and owned package cleanup. These are four successful installed signing sessions with the stronger precondition. No product GTK fix or resolution of ordinary keyboard timing is claimed. [First diagnostic run](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46122678514) · [Same-code repeat](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46122889502)

## Standalone ordinary-keyboard diagnostic

The [optional GTK-only fixture](../../apps/starbank-desktop/verification/gtk-chooser/README.md)
reproduces the same realization critical without the editor, RFD or bank contents.
It starts from Recent and submits a complete ordinary Slash or Ctrl+L command,
then requires GTK's processed key release before inspecting Location. Accepted
attempts also require real cancellation, exactly one response and window absence.

Three local arm64 container experiments on GTK 3.24.41 retained both passes and
failures. The first baseline rejected Slash and accepted Ctrl+L. The first
interleaved animation comparison accepted 3/3 default Slash and 0/3 default
Ctrl+L attempts; the maintained-fixture repeat accepted 2/3 and 0/3 respectively.
Each comparison accepted all six attempts with animations disabled in the
isolated chooser process. In the maintained repeat all four rejected children
reported the realization critical and SIGTRAP, while all eight accepted children
exited normally. The fixture records the actual animation-setting readbacks,
native exit codes and reached phases. Its README and selected event transcript
preserve the environment and scope.

This supports a transition-related hypothesis and demonstrates that a
reproduction does not require the app's full event-loop lifecycle. It does not
establish a product fix. GTK settings apply across a screen, and the native
chooser exposes no supported per-dialog animation control. The default
application screen's animation setting is unchanged. These standalone experiments alone do not close the ordinary-keyboard obligation;
later integrated evidence follows.

## Integrated ordinary-keyboard picker steps

The installed Linux WebView step passed on both x64 and arm64 at `e8034d8`
in [run 46202908485](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46202908485)
and again with the unchanged picker runtime at `f6184c5` in
[run 46203096305](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46203096305).
These are four executions of the installed WebView workflow, including four
external-signing cases, rather than four total application sessions. Both runs
completed all thirteen jobs successfully, including their separate resource
measurements and owned package/helper cleanup.

At those revisions, the [native picker dispatcher](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/blob/7e0de693eb7bba5bfcb6a1a71b70e56583a68155/apps/starbank-desktop/src-tauri/src/native_picker.rs)
routes all seven existing picker construction sites through the opt-in Linux
GTK methods; other platforms retain their prior native calls. The implementation
checks ownership/setup before constructing the Native chooser, caches one
process-lifetime X11 display context and gives each dialog an invisible,
unrealized parent on that context. Only the isolated screen's animations are
disabled; the default application settings remain unchanged. Setup failures are
typed errors mapped to the existing unavailable result, while cancellation stays
`Ok(None)`. Routing all seven sites is implementation scope, not a claim that
each site has separate installed interaction coverage.
[Context and proxy](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/blob/7e0de693eb7bba5bfcb6a1a71b70e56583a68155/third_party/rfd/src/backend/gtk3/picker_display.rs) ·
[Error contract](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/blob/7e0de693eb7bba5bfcb6a1a71b70e56583a68155/third_party/rfd/src/gtk_picker_error.rs) ·
[RFD verification](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/blob/7e0de693eb7bba5bfcb6a1a71b70e56583a68155/third_party/verification/rfd/README.md)

The [Location driver](../../apps/starbank-desktop/verification/linux-gtk-dialog.mjs)
now sends a complete ordinary Slash press/release before its first native
Location observation. The former wait for mapped Location between keydown and
keyup is removed. Exact text/focus checks after release, the existing Ctrl+L
paths and fatal-critical handling remain. The successful installed steps qualify
that ordinary-input driver with the integrated adapter on the recorded Linux
runners; they are distinct from the standalone 100 Slash plus 100 Ctrl+L reuse
cycles and do not turn the earlier failures into passes.

In the first run, each architecture logged four complete Slash submissions,
followed by exact native Location text and Return: two external-bank selections,
manual collection import and relocated collection recovery. Both also passed the
existing Ctrl+L-based Export Copy, Save As and signed-copy paths with exact output
checks. Neither job logged a GTK/GDK/GLib critical or `WIDGET_REALIZED_FOR_EVENT`.
[First x64 log](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46202908485/job/141158934017) ·
[First arm64 log](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46202908485/job/141158934059)

Wayland, actual portal dialogs, newer GTK versions and game acceptance remain
unqualified. These finite runs do not establish every timing condition or replace
the separate resource, cleanup and full-matrix results.

## Malformed context and repair

The `da404e3` fixture enters the nonempty malformed author handle `1-S2-X-9911` with the valid player and bank stem above. Check signature must return exactly `The bank operation was refused. invalid author handle`, with no signature status or output. Both source files and the active dirty edit must remain intact. The fixture then repairs the real author input using Ctrl+A, Backspace and WebDriver text input, confirms the error cleared and the exact valid context returned, and continues through the unsigned check and byte-exact signed-copy assertions.

All eleven jobs passed in [run 46123116220](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46123116220). Both installed Linux WebView steps executed the rejection, keyboard repair and signed-copy checks, including final file comparisons after discard-close. Both named GTK filter tests, native tests, resource measurements and owned package cleanup passed. This records a native rejection-and-repair case, not a broader claim about every malformed context.

## Cancellation and reopen

The `d458b9a` fixture, included in `3208117`, fills the first signing form with a distinct context and reads all three fields back before selecting Cancel:

| Form field | Cancelled value |
| --- | --- |
| Map author handle | `1-S2-1-7711` |
| Player handle | `1-S2-1-7722` |
| Bank name without extension | `CancelledBank` |

No signature check or export is requested for that context. After Cancel, the fixture requires the signing form to close and the original `Current.SC2Bank` to remain editable with Gold `1,234`, unsaved changes in one section, enabled Undo, no draft and no queued foreign bank. Both sources remain byte exact and the output is absent.

The fixture then opens the real GTK source chooser again and selects the same unsigned foreign bank. All three fields in the reopened form must be blank. It continues through the malformed-author rejection, keyboard repair, unsigned check and independent 170-byte signed-copy comparison described above. The settings opt-out, active dirty edit and post-Discard source/output checks remain required.

All eleven jobs passed in [run 46124016561 at `3208117`](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46124016561). Both installed Linux architectures executed this entered-context Cancel/reopen sequence and the subsequent complete signing case. Both named GTK filter tests, native tests, resource measurements, owned helper cleanup and package purge passed.

This UI evidence shows that the cancelled form values were discarded and the reopened form started blank. It does not independently establish native source-ID revocation; [registry tests](../../apps/starbank-desktop/src-tauri/src/external_sign/tests.rs) cover revoked and cross-window sources separately. It does not qualify cancellation during an in-flight check/export, every Cancel path or ordinary GTK keyboard timing.
