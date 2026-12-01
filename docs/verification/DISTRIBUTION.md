# Package qualification

Some measurements below refer to revisions from before the history rewrite. [Historical evidence and revision availability](VERIFICATION_REGISTER.md#historical-evidence)

## macOS arm64 disk image

The debug DMG was built at `dfe70d8f9e23b5a0596254a51681629f1a294ae9` on macOS 14.7.2 arm64 using Xcode SDK 15.2, Rust 1.100.0, Node 24.22.3, pnpm 12.23.0 and Tauri CLI 2.12.6. The source archive SHA-256 was `876db8de99fb989b1c4b56e8fc3650e5e8fec074124c7d08cf028a1fc773de31`.

```sh
export CARGO_NET_OFFLINE=true CI=true
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=3
pnpm install --offline --frozen-lockfile
cd apps/starbank-desktop
pnpm exec tauri build --debug --no-bundle --no-sign -- --locked
pnpm exec tauri bundle --debug --bundles dmg --no-sign
```

The resulting `StarBank Reloaded_0.1.0_aarch64.dmg` was 9,435,921 bytes with SHA-256 `5370a17a690bfa2bd41956d7fb98b349aade7f95df4e81c58d483ec85711d98c`. `hdiutil verify` passed. Read-only attachment confirmed the HFS volume, Applications alias, arm64 executable, bundle identifier and version. The executable had an ad-hoc signature and no signing team. The app declared `.SC2Bank` with the Editor role, Alternate rank and imported type conforming to `public.xml`. The volume detached cleanly. Finder installation from the image, notarization and default-handler behavior remain outside this check.

## Debian arm64 package

The Linux package was rebuilt at `958668c5e458dfe87fac35182455ea60ee28b16e` with the [Linux bundle configuration](../../apps/starbank-desktop/src-tauri/tauri.linux.conf.json) and [launcher template](../../apps/starbank-desktop/src-tauri/linux/starbank.desktop) applied. The clean source used the frozen frontend install and production Vite assets, Rust 1.100.0, Debian 12 arm64, and the official GNU arm64 Tauri CLI 2.12.6 release archive with SHA-256 `1961bbe130567adce85bf6ff070a5839efe184f3fce74b95a653b0663c335315`.

```sh
pnpm install --offline --frozen-lockfile
pnpm --filter starbank-desktop run build:webview
export RUSTUP_TOOLCHAIN=1.100.0 CARGO_NET_OFFLINE=true CI=true
cargo build --offline --locked -p starbank-desktop --features custom-protocol
cd apps/starbank-desktop
cargo tauri bundle --debug --bundles deb --no-sign
```

The resulting `starbank-reloaded_0.1.0_arm64.deb` was 9,309,134 bytes with SHA-256 `6ca75c4db715e948fe095c144b883b79f5cf9a802060b6b1d72c22377a82dc20`.

- The package identifies as `starbank-reloaded` in section `utils`. The launcher displays StarBank Reloaded in the Utility category. The app retains bundle identifier `org.starbank-reloaded.desktop`. The payload contains the binary, icon and launcher, and declares GTK3 and WebKitGTK 4.1 dependencies.
- A disposable container with networking disabled installed it with `dpkg -i`. It resolved the declared runtime libraries and opened the branded 850×500 welcome window in Xvfb as an unprivileged user.
- `dpkg --purge starbank-reloaded` removed the app and launcher. Checksums of the synthetic bank, its backup and existing MIME defaults remained identical. The package contains no installation scripts and declares no MIME handler.

## Continuous headless package qualification

All eleven jobs passed at `42d4714`. For REQ-DIST-01, both ephemeral Noble x64 and arm64 runners installed the exact verified Debian package with `dpkg --install`, checked configured version/architecture and launcher ownership, and ran the Xvfb editor workflow as the normal CI user from `/usr/bin/starbank-desktop`. Both installed binaries passed queued opening, typed Table edits, Apply/Raw, exact Export Copy, dirty-open Cancel/Undo/Redo/Discard, and byte preservation. Each leg passed 109 desktop tests and purged its owned package; executable and launcher absence checks passed. [Installed run](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46086594865) The runners already have build dependencies installed, so this does not qualify dependency resolution on a minimal system, graphical file-manager launching, signed release packaging or MIME-default registration. That revision did not advertise a Linux MIME handler; the optional registration added later is described below. The later minimal-Ubuntu checks below qualify dependency retrieval separately from that installed UI run.

At `bd23d78`, both installed Linux binaries also passed the actual Settings auto re-sign change and native Save-before-open → `Save Bank As` path, ending with a clean third bank and byte-exact source, export and saved-copy checks. Both packages passed owned purge and absence checks. This is an unsigned context-free copy, not automatic-signing acceptance. [Save As evidence](IMPLEMENTATION.md#native-unsaved-dialog-response-compatibility)

Run `46064339302` at `6b26129` passed all eleven jobs. The macOS runner built an unsigned debug `StarBank Reloaded.app` and checked its arm64 Mach-O executable, icon, bundle identity/version, SC2Bank Editor/Alternate association and imported XML UTI. Linux x64 and arm64 runners built fresh Debian packages and extracted them without installing or launching them. Checks verified package architecture, executable ELF header, launcher, icons, GTK3/WebKitGTK dependencies and the absence of MIME-default or maintainer-script changes. Nine valid/corrupted metadata fixtures test the verifier. These are unsigned debug payload checks, not signed release or interactive file-association acceptance. [Verifier](../../apps/starbank-desktop/verification/verify_package.py) · [macOS job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46064339302/job/140725907309) · [Linux x64](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46064339302/job/140725907231) · [Linux arm64](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46064339302/job/140725907107)

The same run's silent Windows installer check created an otherwise absent application-data namespace and four exact synthetic settings, backup, sidecar and recovery sentinels. All hashes survived install and uninstall. Cleanup checked the exact unchanged files and removed only those files and two empty owned directories; failures retain evidence. The test does not claim those opaque sentinels form a valid backup catalog. Windows desktop tests passed 100/100. No application, Explorer or file manager was launched by the new checks. [Windows job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46064339302/job/140725907307)

## Minimal Ubuntu Debian dependency qualification

For REQ-DIST-01 and WP-16, both minimal-Ubuntu steps at `9b403fd` passed in [run 46137050357](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46137050357): [x64 job 140954559856](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46137050357/job/140954559856) and [arm64 job 140954559982](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46137050357/job/140954559982). The full matrix and later host-job resource and purge stages were still pending when this evidence was recorded.

Each architecture used two independent fresh native-architecture Ubuntu 24.04 containers pinned to `docker.io/library/ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`. Before installation, the verifier required no product or declared GTK/WebKit runtime package records, no listed GTK/WebKit/X11/xdo development packages or display-test tools, and no existing app payload. The exact CI-built DEB was mounted read-only; its SHA-256 and package name, version and architecture had to match the host input and native container architecture.

The negative container had no network. It unpacked the verified DEB, required configuration to fail with both specific missing GTK and WebKit dependency diagnostics and the unpacked package state, verified installed payload identity and then purged the owned package. The separate positive container used APT with `--no-install-recommends` to retrieve and configure the local DEB's dependencies without a development-package bootstrap. It required a configured package, a clean dependency/database check, exact binary and launcher SHA-256 matches to the extracted DEB, and package ownership of those installed files. Dynamic-loader `--verify` and `--list` checked linked ELF dependencies without entering application main. Owned package purge and payload absence passed in both containers; only their returned IDs were used for container cleanup. [Verifier](../../apps/starbank-desktop/verification/linux-minimal-dependencies.sh) · [CI integration](../../.github/workflows/ci.yml)

The current positive probe selects the fixed Ubuntu Azure archive only for amd64 on GitHub Actions. The same runner successfully fetched its signed Noble indexes there while direct archive/security connections failed. The verifier requires exactly the two expected archive/security URI fields before changing their hostnames; suites, components, `Signed-By` and signature verification remain unchanged. The negative offline container, arm64 and local-host defaults keep the image sources. There is no mirror fallback or host package-cache import, and any index-refresh error fails qualification. Fresh-container execution of this profile remains pending. [Runner failure and source evidence](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46424731781/job/141868668364) · [Azure archive documentation](https://learn.microsoft.com/en-us/troubleshoot/azure/virtual-machines/linux/apt-common-issues-in-ubuntu)

This qualifies dependency retrieval, configuration and linked ELF resolution on that pinned base, not the smallest possible dependency set, every dynamically loaded module/resource, or application runtime behavior. No GUI or application main was launched by these checks. The packages remain unsigned debug builds; minimal-system GUI launching, signed release packages and the existing platform association acceptance remain separate work. Exact resolved package versions and artifact hashes are not reproduced here because their job-log values were not yet collected.

### Optimized dependency-download deadline

At `d75fbf6`, the x64 optimized dependency step reached its eight-minute limit while APT was still fetching the resolved signed graph. The last recorded transfer was WebKitGTK's 25.5 MB package, 55 seconds before termination; no dependency rejection or download error was logged. Installation, loader verification, purge and performance did not complete and are not qualified by that run. [Timed-out positive installation](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46709884373/job/142866126121)

Only the optimized dependency step now permits twelve minutes. At the observed start time that would leave 36m02s under the unchanged 55-minute job budget, including the separate unchanged twelve-minute measurement bound. The debug dependency limit, fixed signed repository, one install attempt, negative control, payload/loader/purge assertions and measurement gates are unchanged. Actionlint and whitespace/docs checks passed; successful execution under the new deadline remains pending a fresh run.

## Windows running-instance delivery

The Windows association passes a selected bank through startup arguments. The desktop claims a logon-scoped local pipe before creating its window and forwards subsequent launches into the existing guarded pending-open queue. The sender reports refusals or uncertain delivery without automatically retrying. A retained handle keeps endpoint ownership while an editor is active even if the listener stops. Five native headless transport probes, including endpoint retention, passed at `933feec`. At `836efb7`, the windowless app-queue integration and all 97 Windows desktop tests passed. Explorer delivery and foreground focus remain unverified. [Transport and desktop qualification](../../crates/platform/starbank-instance/verification/WINDOWS_INSTANCE.md)

## Windows x64 NSIS

### Pinned build-tool preparation

At `2596bbc`, the Windows release executable compiled, but Tauri rejected the downloaded NSIS 3.13 ZIP hash before installer verification. The run finished thirteen passed jobs, that failed release job and one macOS native Rust job canceled before execution. The failed response body is unavailable, so its cause is unknown. A fresh bounded download matched the unchanged CLI 2.12.6 SHA-1 pin and the publisher's SHA-256. [Failed release job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46625605899/job/142566386783) · [Pinned tool definition](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.6/crates/tauri-bundler/src/bundle/windows/nsis/mod.rs#L32-L42) · [Publisher ZIP digest](https://github.com/tauri-apps/binary-releases/releases/expanded_assets/nsis-3.13)

Both Windows CI builds now prepare the same NSIS ZIP and utility DLL with at most three bounded fetch/checksum attempts each. Both the existing CLI SHA-1 and independently published SHA-256 must match before archive parsing or cache publication. Response bodies and signed redirect URLs are never logged. Persistent mismatches fail; no pin, CLI version or installer-verification condition changed. [Preparation](../../apps/starbank-desktop/verification/prepare_windows_nsis.py) · [Publisher DLL digest](https://github.com/tauri-apps/nsis-tauri-utils/releases/expanded_assets/nsis_tauri_utils-v0.5.3)

A CI-only configuration selects Tauri's documented workspace-local `target/.tauri/NSIS` cache; the application configuration and editing behavior remain unchanged. Preparation refuses an existing or redirected cache, checks archive paths, expansion bounds and required tool files, then publishes the verified toolset with a Windows no-overwrite rename. The normal bundler retains its own executable/plugin checks. Ten portable synthetic cases passed, including persistent/transient bad bodies, both checksum gates, unsafe paths/links/case collisions, expansion limits and preservation of an existing cache. A separate local test verified and extracted the real 2,363,925-byte ZIP and 34,304-byte DLL, then removed its owned temporary cache without executing any binary.

At `174c57d`, all fifteen jobs passed in run `46636082520`. Both fresh Windows jobs verified the ZIP and DLL on their first bounded attempt, published the local cache, built their respective unsigned installers with the normal pinned CLI, and passed silent install/uninstall qualification. The debug and release checks preserved the synthetic default-handler, bank, settings, backup and recovery sentinels and verified the installed executable hash. The macOS native job separately passed 337 ordinary tests, 100 crash-stress cases and both disposable APFS out-of-space/retry cases. No application, Explorer or Finder interaction is inferred from the installer checks. [Debug installer](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46636082520/job/142602817463) · [Release installer](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46636082520/job/142602817383) · [Complete passing run](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46636082520)

The [Windows desktop CI job](../../.github/workflows/ci.yml) builds an unsigned debug installer with the current per-user NSIS hooks and runs the [silent installer checks](../../apps/starbank-desktop/verification/windows-nsis.ps1) on a fresh GitHub-hosted Windows runner. The checks cover Open With registration and the quoted executable and filename, preserve a synthetic default handler and bank through uninstall, and compare the installed executable's SHA-256 with the fresh build after applying the expected Tauri 2.12.6 bundle marker. A failed check logs the expected and observed registry values and hashes without uploading binaries. [Tauri 2.12.6 bundler](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.6/crates/tauri-bundler/src/bundle.rs#L35-L89)

Local validation passed with actionlint, the PowerShell 7.5.4 parser, and PSScriptAnalyzer 1.24.0. Synthetic probes covered the marker change, path guards, failure reporting, and cleanup.

On November 27, 2026, run 45984131228 at `4143952` built `StarBank Reloaded_0.1.0_x64-setup.exe` and passed the silent install and uninstall check on its fresh Windows Server 2025 x64 runner (image `windows-2025-vs2026 20261116.315.1`). The harness verified the quoted Open With registration, removal of the owned registration and executable files, preservation of the synthetic default handler and bank bytes, and the expected installed executable SHA-256. The job later failed a separate desktop test. This check exercised the installer and uninstaller without launching the application or Explorer. Explorer open flows, native Windows writes, signed release artifacts, and final rights and license approval remain open. [Windows desktop job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/45984131228/job/140455268670) · [Hosted workflow evidence](IMPLEMENTATION.md#hosted-ci-at-4143952)


## Unsigned release-package CI

`2feeb3e` adds separate macOS and Windows release-package jobs while retaining the existing debug qualification. Both use the locked Tauri CLI's default release build with `--no-sign` and Cargo `--locked`; they neither launch the app nor publish a release. The macOS verifier checks the release app payload. The NSIS verifier accepts only the closed `debug` or `release` profile, defaults to debug for existing callers, and binds the selected source executable and installer to the same profile directory.

In run 46436437734, the Windows release job built `target/release/bundle/nsis/StarBank Reloaded_0.1.0_x64-setup.exe` and passed the release-profile silent install/uninstall check. It verified Open With registration, the explicit default-handler sentinel, exact synthetic bank and settings/backup/recovery hashes, and installed executable SHA-256 after Tauri's metadata marker. This is unsigned release-installer evidence without application or Explorer launch. The macOS release job was still queued when this record was written; the full run had unrelated native UI and Firefox failures recorded in the implementation evidence. [Windows release job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46436437734/job/141909563874) · [Native and browser boundaries](IMPLEMENTATION.md#installed-traversal-and-remaining-failures-at-d9e586f)

At `16d647c`, hosted macOS 15 arm64 release packaging also passed. The job built the optimized release app with the locked CLI and Cargo arguments, skipped distribution signing, and ran the existing static ARM64 payload verifier successfully. No app launch, installation, Finder opening, notarization or publication occurred. This establishes the separate hosted package result; the full run still had two installed Linux tooltip failures. [Hosted macOS release job](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46441062275/job/141925886123)

## Local optimized macOS app at `16d647c`

A headless local build passed on macOS 14.7.2 (23H311) arm64, Xcode 16.2 (16C5032a) with selected SDK 15.2, Rust 1.100.0 (`0ef1bc386059596dada8fb65b50425aab2ea637a`), Node 24.22.3, Vite 8.3.8, Tauri CLI 2.12.6 and Python 3.14.0. The build started at `530b52c`; only verification JS and documentation changed before the receipt at `16d647c`, with no relevant app, configuration or dependency input changes. Cargo's actual compiler artifact reported optimization level 3, debug assertions off, test profile off and `custom-protocol`, `default`, `desktop` features. The offline locked build completed in 2m10s with three Cargo jobs; this is an observation, not a performance budget or warning-free claim. Fifty existing RFD warnings remained.

Executed commands from the repository root, with pinned Node on PATH:

```sh
(cd apps/starbank-desktop && node node_modules/vite/bin/vite.js build)
RUSTUP_TOOLCHAIN=1.100.0 CARGO_BUILD_JOBS=3 cargo build --release --offline --locked -p starbank-desktop --features desktop,custom-protocol --message-format=json-render-diagnostics
(cd apps/starbank-desktop && CI=true CARGO_NET_OFFLINE=true node node_modules/@tauri-apps/cli/tauri.js bundle --bundles app --features desktop,custom-protocol --no-sign --ci)
python3 -B apps/starbank-desktop/verification/verify_package.py target/release/bundle macOS ARM64
```

That build produced `target/release/bundle/macos/StarBank Reloaded.app`. Its three files total 16,222,194 bytes. The 16,216,912-byte executable has SHA-256 `a81cbebbb33859cab0ebe2bda4d24659818b43ffb6b9a75b2190171f0b521e49`, identical in the source and app payload. The verifier checked arm64 Mach-O, version/identity, icon, Editor/Alternate SC2Bank association and imported XML UTI. Code-signature display reported linker ad-hoc signing with no TeamIdentifier and unbound plist/resources; no distribution signing or notarization was performed. The app was not launched, installed or opened through Finder, and no DMG was created or mounted. This is local macOS 14 package evidence, not the separate hosted macOS 15 result or signed-release acceptance.

A package-only rebuild for runtime commit `ae37cbd`, inspected at `18b84b7`, passed the same offline locked compilation, existing-binary bundling and static ARM64 payload verifier. The fresh compiler artifact retained optimization level 3, debug assertions/test profile off and the same features. Its source and packaged executable each measured 16,216,912 bytes with SHA-256 `6db3cf76a610ef4b6f4da2773e14f21e984cc5bcfa9ee4591641b320ad759f07`; plist/icon hashes and the three-file total were unchanged. Prior task-owned artifact hashes were checked before replacement. This is package evidence only: the subsequent `18b84b7` installed Linux run exposed a first-layout keyboard regression, recorded in the implementation evidence. No app launch or native UI acceptance is inferred from that rebuild.

## Local optimized macOS app at `4057109`

The same headless macOS 14 arm64 build sequence passed at `4057109`, incorporating runtime fix `a34b326`; only implementation evidence changed between those revisions. The previous task-owned executable and exact three-file app inventory were checked before replacement. Node 24.22.3/Vite 8.3.8 rebuilt the renderer, and Rust 1.100.0 completed the offline locked release build in 27.79 seconds with three jobs and fifty existing RFD warnings. The actual fresh compiler artifact reported optimization level 3, debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features. Existing-binary unsigned bundling with Tauri CLI 2.12.6 and the static ARM64 package verifier passed.

The source executable before and after bundling and the packaged executable each measured 16,216,912 bytes with SHA-256 `352d7d40d05aa6adeac76df195b07e23be61551d473c503f2de15b723efd1ffe`. The three-file app total remained 16,222,194 bytes; plist and icon hashes were unchanged. The local receipt SHA-256 is `f6a2fad4f5f2f1a1b31063c394235821cf1bd5a85dee734a0f2444ee3a93e151`. This records a reproducible package observation, not a timing budget, warning-free build, distribution signature, notarization or installed-open acceptance. No application, Finder or DMG was launched.

## Local optimized macOS app at `178ed0b`

After the bulk-input fix, the same headless macOS 14 arm64 sequence rebuilt and verified the app at `178ed0b`. The previous executable and exact three-file inventory were checked before replacement. The offline locked Rust 1.100.0 build took 30.26 seconds with three jobs and fifty existing RFD warnings; the fresh compiler artifact retained optimization level 3, debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features. Vite 8.3.8 with Node 24.22.3, unsigned existing-binary bundling with CLI 2.12.6, and the static ARM64 package verifier passed.

The source executable before and after bundling and packaged executable each measured 16,216,912 bytes with SHA-256 `e61ee9ffdb8ae5c4f51d2c032cfe4593c9d11b34e1f2e8ce605befdf2be7af8b`. The exact three-file app total remained 16,222,194 bytes with unchanged plist/icon hashes. Receipt SHA-256: `273c4d2a9a8836535a713101a9bad24355c5f339ff0e755a54cc8a8416905956`. Later touch work changes only verification code and documentation. The retained app contains the bulk-input runtime; no app launch, installation, distribution signing, notarization or publication occurred.

## Local optimized macOS app at `8ce46b6`

The same headless, offline locked sequence rebuilt the optimized app with the legacy profile filename fix at `8ce46b6`. The retained executable and exact three-file app inventory were checked before replacement. Rust 1.100.0 completed in 35.82 seconds with three jobs; its fresh compiler artifact retained optimization level 3, debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features. Node 24.22.3/Vite 8.3.8, unsigned existing-binary bundling with Tauri CLI 2.12.6 and the static ARM64 package verifier passed. Fifty existing RFD warnings remained.

Source executables before and after bundling and the packaged payload each measured 16,216,576 bytes with SHA-256 `01f74f6f4b325d47cc2a9ab59557c4cb977a7adaa481e034e4faff7873f961cb`. The app's three files total 16,221,858 bytes; plist/icon hashes are unchanged. Receipt SHA-256: `87b92f404b49a2f39cbd135b596ce9506e7dd08e97f092bcfaa94bd1b40ae8a0`. This is a verified unsigned local package observation, not a performance-budget claim, app launch, installed-open test, distribution signing or notarization.

## Local optimized macOS app at `9f10299`

The guarded headless build refreshed the app with the accessible Tools refusal at `9f10299`; the other new changes are verification fixtures. The previous source executable and exact three-file app inventory were checked before replacement. Rust 1.100.0 completed the offline locked build in 32.71 seconds with three jobs, actual optimization level 3, debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features. Node 24.22.3/Vite 8.3.8, Tauri CLI 2.12.6 unsigned existing-binary bundling and the static ARM64 verifier passed. Fifty existing RFD warnings remained.

Source executables before/after bundling and the packaged payload each measured 16,216,576 bytes with SHA-256 `fa5f15e281daa8409d16f5359c530cef5d7f0f9f9a3e4608f03a198942bba26c`. The three-file app total remains 16,221,858 bytes with unchanged plist/icon hashes. Receipt SHA-256: `ba09a0226b8f197542725cb647f16f4471662fa0dfbf16b96280270604a0b786`. No native app, Finder or game was launched, and no distribution signing or notarization occurred. Native accessibility and installed-open acceptance remain separate.

## Optional Linux file association

For WP-16 / REQ-DIST-01, the Linux package now advertises `application/x-sc2bank` with a case-insensitive `.sc2bank` glob and `Exec=starbank-desktop %F`. Debian and RPM file maps include the single XML definition; RPM packaging remains unqualified. The package contains no MIME default files, generated association caches or maintainer hooks. Existing startup argument handling remains unchanged.

The Debian payload verifier requires the exact launcher and XML, rejects added default files, and checks the existing executable, icons and dependencies. The minimal-Ubuntu probe additionally verifies ownership, exact payload hashes and owned purge for the MIME file. A separate private-XDG probe regenerates databases from the exact package, checks uppercase/lowercase/mixed-case names and XML/backup exclusions, preserves a synthetic explicit prior default byte for byte, and checks actual GIO multi-file expansion through an isolated argument recorder. It launches neither StarBank nor a file manager and does not test installed system-cache trigger timing, application delivery or running-instance behavior. [Association probe](../../apps/starbank-desktop/verification/linux-file-association.sh)

Local checks passed all 12 payload-verifier tests, Bash and embedded POSIX-shell syntax, ShellCheck, Biome, merged configuration validation against the locked Tauri CLI schema, XML parsing, actionlint and whitespace checks. Docker remained stopped, so no local Linux package/GIO result is claimed. Both ordinary and release Linux CI jobs select the actual Debian probe; the hosted result is recorded below. Graphical file-manager opening, installed default selection and RPM acceptance remain separate work.

At `cb23934`, both ordinary x64/ARM64 jobs and both optimized release jobs passed the actual Debian private-XDG association probe and the following fresh minimal-system dependency check. The hosted probe verified the existing explicit default bytes and exact multi-file arguments using the packaged launcher. All four minimal-container probes verified the MIME file's exact package hash, ownership and purge. The corresponding installed host checks verified ownership and absence of the owned file and symlink after purge. Both optimized Linux resource jobs passed. This does not test installed system-cache trigger timing, application/file-manager delivery or RPM. [Run 46438194942](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46438194942)

## Local optimized macOS app at `ba0170d`

The headless package refresh includes the separate batch-placement capability while keeping Windows activation disabled. Before replacement, the exact previous three-file app, source executable and recorded `9f10299` hashes matched. Node 24.22.3/Vite 8.3.8 and the Rust 1.100.0 offline locked release build passed, using three jobs in 29.53 seconds. The actual compiler receipt records fresh=false, optimization level 3, debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features. Fifty existing RFD dependency warnings remained.

Unsigned app-only bundling with Tauri CLI 2.12.6 and the static macOS ARM64 verifier passed. Source executable hashes before/after bundling and the packaged executable matched: 16,213,008 bytes, SHA-256 `3eabcc786912459e2928784a74251cb96096bea1e629f89c19e6443d414a1e31`. The exact app inventory is three files in three directories, totaling 16,218,290 bytes; the 1,922-byte Info.plist and 3,360-byte icon retain their earlier recorded hashes. The inspected receipt SHA-256 was `e8afb1551f8deddf029271721c4abdc4dd9b06209e5a698d6dc7ffbb3b9b69ac`. After receipt review, the exact eleven inventoried scratch files and their empty directory were removed; the usable app remains in `target/release/bundle/macos/StarBank Reloaded.app`.

The host was macOS 14.7.2 (23H311) arm64, Xcode 16.2 (16C5032a), SDK 15.2 and Python 3.14.0. The executable has only its linker ad-hoc signature: no Team ID, bound Info.plist or sealed resources. No app, Finder, browser, game, installer or DMG was launched during packaging. This is local unsigned package evidence; distribution signing, notarization, installed native UI and hosted macOS 15 qualification remain separate.

## Local optimized macOS app matching `6e8316e`

The headless refresh includes the owned dialog adapter, registry-only RFD selection, shared signing form and manual worker commands. The exact previous three-file `ba0170d` app matched its recorded hashes before replacement. On the same macOS 14.7.2 arm64/Xcode 16.2/SDK 15.2 host, Rust 1.100.0 built offline and locked with three jobs in 34.55 seconds. The actual compiler artifact was fresh=false, optimization level 3, with debug assertions/test profile off and `custom-protocol`, `default`, `desktop` features; no warnings were emitted. Compilation began at `7347b3a` plus frozen browser changes, whose seven changed/new input hashes were subsequently verified against `6e8316e`. The additional committed changes were documentation only.

Node 24.22.3/Tauri CLI 2.12.6 app-only bundling used the already validated Vite 8.3.8 desktop output without another frontend build. Static ARM64 package verification passed. The source executable before/after bundling and packaged payload match: 16,248,992 bytes, SHA-256 `1aa88f9b0252e5736f2e30b4db7fd98e0bda206963f8f807e33f959af060d861`. The exact three-file/three-directory app totals 16,254,274 bytes; Info.plist and icon retain their previous hashes. Receipt SHA-256 was `c7e97b6168cd25a4dd4970d74ac004c28434a4de0be950eb4e4b6ad008f2d967`. Independent receipt and artifact review passed; the exact eleven scratch files were removed after review. The app remains in `target/release/bundle/macos/StarBank Reloaded.app`.

The executable retains only a linker ad-hoc signature: no Team ID, bound Info.plist or sealed resources. No application, Finder, game, installer or DMG was launched for packaging. This is local unsigned build evidence, separate from the headless browser tests, hosted package checks, distribution signing, notarization and installed native acceptance.

## Remaining release inputs and acceptance

Green headless runs establish their recorded cases. Required release dependencies still include:

- Owner approval of the release license and distribution notices under REQ-MIG-02, and approved performance budgets under REQ-PERF-01.
- Documented SC2-generated captures with build details, actual game-profile identity evidence and the remaining game acceptance described in the verification register.
- A selected static hosting destination and deployment access, plus configured package-signing access for the intended release targets.
- Remaining installed-platform, assistive-technology, physical-input and durability acceptance in the register. Their open status records missing evidence; environment availability still needs to be established where relevant.

These inputs do not replace the remaining engineering and qualification work. Review every Required acceptance row before a feature-parity release; exceptions require explicit owner approval. Deferred and Proposed scope remains separate. [Requirements](../REQUIREMENTS.md) · [Acceptance register](ACCEPTANCE_REGISTER.md) · [Verification obligations](VERIFICATION_REGISTER.md) · [Work-package scope](../work-packages.md)
