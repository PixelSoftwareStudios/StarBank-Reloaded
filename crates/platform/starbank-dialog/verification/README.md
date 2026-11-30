# Linux native dialog boundary

WP-02 / REQ-ENG-02 and WP-13 / REQ-UI-09, with safe-navigation requirements REQ-EDIT-07 and REQ-SAVE-01.

The crate owns plain dialog requests and Linux GTK object lifetimes; it does not depend on Tauri, access banks or expose GTK objects across threads. `native-gtk` is optional and Linux-only. The ordinary workspace matrix runs model validation without display dependencies. The desktop dispatches onto the existing GTK owner and returns only owned Rust data through its bounded channel.

The backend uses safe GTK references and one audited consuming widget-destruction leaf. A response takes local state once, copies its result and defers disposal to an owner-thread idle callback. Chooser disposal, hidden-parent destruction and lease release precede completion. An abandoned receiver does not move or destroy GTK state on an executor thread. The cached X11 context and partial initialization failures are deliberately process-scoped; the secondary display is never explicitly closed per dialog. Other backends and default-animation-disabled operation do not receive the X11 isolation lease guarantee.

On macOS arm64 with Rust 1.100.0, both portable model tests, strict all-target Clippy and warnings-denied rustdoc passed offline and locked. These do not compile or execute the Linux GTK feature. Independent source review found and corrected a prompt traversal that would have made action-button labels selectable; only the immediate message-area labels now change, matching the existing behavior. Linux compilation and all native execution remain pending.

Both Linux desktop CI legs select warnings-denied `native-gtk` Clippy and the ordinary feature libtests without a display. A separate private HOME/XDG/TMP, Xvfb and D-Bus step runs exactly:

```sh
cargo test --locked -p starbank-dialog --features native-gtk --lib \
  session::tests::native::native_dialog_owner_cleanup_precedes_completion_and_releases_picker_lease \
  -- --ignored --exact --test-threads=1 --color never
```

The fixture explicitly uses X11, `GTK_USE_PORTAL=0` and fatal GTK criticals. It tests actual chooser and prompt objects, accepts/cancels/deletion responses, duplicate responses, weak finalization before completion, lease reuse, abandoned receivers and unchanged application display/settings/source bytes. Synthetic response emission is not native keyboard or portal acceptance. The existing installed editor suites must qualify the later app integration separately. In particular, seven configured call sites do not prove seven native UI workflows; Backup Copy still needs its own native acceptance before making that claim.

The RFD fork and its existing ownership gates remain during this standalone qualification. Removing them requires both architecture lifecycle results, app integration with all three async confirmation implementations migrated, unchanged installed suite results, and verified target graphs. The independent GLib security backport remains necessary.

At `c80b69d`, both Linux architectures stopped in the new warnings-denied GTK check before any ordinary or native lifecycle tests ran. The pinned GTK 0.18.2 `add_filter` API consumes `FileFilter`; the candidate passed a reference and failed E0308. The call now transfers the owned filter using that verified API. Formatting and whitespace checks passed; new native execution remains pending. Installed suites downstream of the failure were not reached. [Candidate run](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46531440968)

At `e34449a`, both architectures passed warnings-denied feature compilation and all seven ordinary backend/model cases, with the single native case ignored there. The exact native lifecycle case then actually passed under private Xvfb: one passed, none failed or ignored, in 0.70 seconds on x64 and 2.07 seconds on ARM64. D-Bus diagnostics split libtest's status line, so the wrapper's contiguous-output grep falsely failed after the successful test and prevented the downstream installed suites. The corrected wrapper first lists the exact ignored case, then executes the identical selection and honors its exit status without parsing interleaved output. Actionlint, ShellCheck and seven shell scenarios, including interleaved diagnostics, zero/missing selection, listing failure and an actual failing Rust test, passed. These establish the recorded standalone lifecycle cases, not app integration or a green full matrix. [x64 job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46532625045/job/142250239968) · [ARM64 job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46532625045/job/142250240108)

## Application adapter qualification

At `48c77cf`, both installed old-RFD suites passed the new Backup Copy Cancel/Accept baseline, including exact output and retained source/catalog/editor history checks, and both standalone GTK lifecycle steps passed. The full matrix was still running at integration time. [x64 job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46539731791/job/142274959110) · [ARM64 job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46539731791/job/142274959050)

The application adapter now routes all seven picker construction sites and three asynchronous confirmations through this boundary on Linux. macOS/Windows retain RFD and their existing parent window. Linux dispatch moves owned requests onto Tauri's main thread and returns only owned paths/semantic choices through a bounded channel. A receiver closed before dispatch skips construction; abandonment after showing retains the dialog until native response, then disposes before attempting completion. Forced process/event-loop shutdown is not qualified. Independent review found no remaining adapter blocker.

With Rust 1.100.0, locked/offline macOS desktop tests passed: 132 passed, none failed or ignored. macOS and Windows MSVC all-target checks and strict Clippy passed; Windows execution and installed Linux integration of this adapter remain pending. Formatting, the source gate (326 Rust files), and documentation/archive validation (50 requirements, 18 work packages, 41 Go files) passed. The RFD dependency, fork and ownership gates remain until the new adapter passes both installed Linux suites; this commit does not claim retirement.
