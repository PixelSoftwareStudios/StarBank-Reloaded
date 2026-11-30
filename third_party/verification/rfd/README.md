# RFD 0.17.2 GTK ownership and picker isolation

`third_party/rfd` contains all 61 files published in `rfd-0.17.2.crate`.
The crates.io archive SHA-256 is
`20dafead71c16a34e1ff357ddefc8afc11e7d51d6d2b9fbd07eaa48e3e540220`.
The package's VCS metadata records revision
`cca0cfa5fc38c2752c9c98f9f5168904a515fd55`. The publisher's MIT license,
copyright notice, and the nested portal license retain their exact release
bytes. [Crates.io release](https://crates.io/crates/rfd/0.17.2) · [Package source](https://github.com/PolyMeilex/rfd/tree/cca0cfa5fc38c2752c9c98f9f5168904a515fd55)

The initial ownership patches affect two files.

- `src/backend/gtk3/file_dialog/dialog_ffi.rs` releases the native chooser's
  constructor reference after destroying the dialog. Single selection checks
  for a missing filename and frees the returned buffer after copying the
  path. Multiple selection frees both the filenames and the list nodes after
  collection. Both selection methods retain the release's UTF-8 filtering.
  [GTK constructor ownership](https://docs.gtk.org/gtk3/ctor.FileChooserNative.new.html) · [GTK destroy contract](https://docs.gtk.org/gtk3/method.NativeDialog.destroy.html) · [GTK single filename](https://docs.gtk.org/gtk3/method.FileChooser.get_filename.html) · [GTK filename list](https://docs.gtk.org/gtk3/method.FileChooser.get_filenames.html)
- `src/backend/gtk3/message_dialog.rs` frees the container's returned list
  nodes after making the labels selectable. The child widgets remain
  borrowed. [GTK container children](https://docs.gtk.org/gtk3/method.Container.get_children.html)

The manifest also records private Linux GTK test hooks in the two backend
files and a test module declaration in `src/lib.rs`. They use test-only FFI
bindings to exercise the same ownership code without changing the production
API. The fixture uses the repository's locked desktop dependency graph.
It runs separately from the source integrity check.

Use Python 3.11 or later on Linux or macOS to verify the vendored tree from
the repository root.

```sh
python3 -B third_party/verification/rfd/check.py
python3 -B third_party/verification/rfd/test_check.py
```

The verifier requires the exact file inventory and digests recorded in
`manifest.json`. For each patched file it reverses the listed hunks, verifies
the restored release digest, then reapplies the same hunks. Each hunk must
match exactly once, and matches must be disjoint. Add
`--original-crate /path/to/rfd-0.17.2.crate` to verify the archive digest, its
complete stock inventory, and the patched digests computed directly from the
archived bytes. These checks cover source integrity.

After building the desktop renderer, run the ownership fixture on Linux with
the normal GTK development dependencies installed:

```sh
python3 -B third_party/verification/rfd/run_ownership.py
```

The runner uses the pinned Rust toolchain and the root locked desktop build's
dependency artifacts. It compiles the actual vendored functions with private
test-only FFI bindings, clears display and preload variables, and requires all seven
named tests to pass. Six getter cases cover valid, missing and invalid-UTF-8
filenames, empty and populated lists, ordering and a defensive NULL list entry.
The message-helper case checks list cleanup while retaining borrowed children.
Payload poisoning detects copying after release; real GLib allocates and frees
the fixture buffers and links. The checks do not initialize GTK or measure heap
usage. CI runs them on Linux x64 and arm64 separately from installed Xvfb tests.

Cargo 1.100 places libraries in separate build-unit directories. The runner
validates all reported `.rlib` paths and supplies their parent directories for
transitive metadata lookup; the six direct `--extern` paths remain exact.
It does not discover dependencies by globbing prior build outputs. A local
Rust 1.100 probe against the root CLI build reproduced E0463 with only the
direct `serde_json` directory, then compiled and passed its single test with
all 93 Cargo-reported directories.

The fixture is authored Rust with the root formatting configuration:

```sh
rustfmt --check --edition 2021 third_party/verification/rfd/ownership.rs
```

## Opt-in X11 picker display isolation

The Linux GTK backend adds `pick_file_with_gtk_isolation`,
`pick_folder_with_gtk_isolation` and `save_file_with_gtk_isolation` to
`AsyncFileDialog`. They retain native chooser construction and portal policy.
Non-X11 backends and an already animation-disabled default display keep the
existing native path. Otherwise, one cached X11 connection has its own screen
and settings, with animations disabled only there. The application's default
display/settings remain unchanged. Each chooser owns a new invisible,
unrealized parent on that isolated screen; the Native chooser is destroyed
and its constructor reference released before the parent is disposed and its
owned reference released.

The context and any setup-failure roots are intentionally retained until process
termination. Setup is attempted once; a cached failure is returned without
opening another connection. Only one isolated picker can hold the context at a
time. This is a process-lifetime resource policy, not a claim that explicit
per-dialog display close succeeds. Earlier standalone experiments reached the
Location action and real cancellation but aborted inside `gdk_display_close`,
including both reference-order variants and a mapped-host control. Those
failures remain failures.

GTK dispatch checks default-context ownership and the recorded owner before
constructing a Native dialog or applying options. Context ownership is not a
query of GTK's initialization thread. Setup and reentry failures return
`GtkPickerError`; a user cancellation remains `Ok(None)`. The desktop maps setup
failure to its existing unavailable result, rather than reporting cancellation.
The hidden parent stays invisible, preserving the pinned Native implementation's
parentless portal request behavior; actual portal and other-backend acceptance
remain separate obligations. [Context implementation](../../rfd/src/backend/gtk3/picker_display.rs) · [Typed errors](../../rfd/src/gtk_picker_error.rs) · [Native parent ownership](../../rfd/src/backend/gtk3/file_dialog/dialog_ffi.rs)

## Local verification and remaining native proof

On the pinned Rust 1.100.0 graph, the Linux runner selected and passed seven exact
tests: the two prior ownership fixtures, three future-state tests and two cache
state tests. The future tests cover setup failure without showing/connecting,
selection/cancellation after owner-side dialog drop, waking outside the state
mutex, and dropping the pending executor future on another thread while the
owner-side handler retains the dialog. The cache tests cover one failed setup
without retry and initialization reentry without a borrowing panic. These mocked
future/cache cases do not establish real GTK thread identity, dialog disposal,
portal behavior or installed keyboard interaction. [Future tests](future.rs) · [Runner](run_ownership.py)

The local Linux desktop suite passed 119 tests with one ignored; macOS passed
128 tests. Desktop Clippy checks passed on both platforms, with the unchanged
vendored upstream warnings still visible. These are local build/test results,
not installed-native acceptance.

Separately, the arm64 Ubuntu 24.04 / GTK 3.24.41 standalone reuse diagnostic
completed 100 ordinary Slash cycles and 100 Ctrl+L cycles, with actual Location,
real cancellation, same-host keyboard health, resource observations and natural
process exit. The recorded object checks observe disposal notifications and
release of the probe's explicit references. They do **not** prove complete
GObject finalization, absence of all retained GTK caches or a leak-free process.
They qualify the standalone process-lifetime experiment, not this integrated
Rust adapter. [Standalone diagnostic scope](../../../apps/starbank-desktop/verification/gtk-chooser/README.md)

The installed Linux WebView step subsequently passed on both x64 and arm64 at
`e8034d8` in [run 46202908485](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46202908485)
and, with the same picker runtime, at `f6184c5` in
[run 46203096305](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46203096305).
Those four installed workflow executions used a complete ordinary Slash
press/release before the first Location observation, without the prior held-key
mapping wait; existing Ctrl+L paths and fatal-critical handling remained enabled.
They are not four total application sessions. This resolves the pending
integrated proof only for those recorded Linux runners. Both runs completed all
thirteen jobs successfully, including their separate resource measurements and
owned package/helper cleanup.

The [app dispatcher](../../../apps/starbank-desktop/src-tauri/src/native_picker.rs)
routes seven existing picker sites to the Linux methods, retaining legacy calls
on other platforms; that wiring is not seven independently qualified UI cases.
The default application screen's animation setting remains unchanged. Standalone
200-cycle evidence and earlier failed close/timing experiments remain separate.
Wayland, actual portal dialogs, newer GTK versions, every timing condition and
game acceptance remain unqualified. [Integrated evidence](../../../docs/verification/LINUX_EXTERNAL_SIGNING.md#integrated-ordinary-keyboard-picker-steps)

The authored future fixture also uses the root Rust formatting configuration:

```sh
rustfmt --check --edition 2021 third_party/verification/rfd/future.rs
```
