import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { lstat } from "node:fs/promises";
import { isAbsolute } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";
import {
  nativePointerPoint,
  parseX11Geometry,
  parseX11Pointer,
} from "./linux-native-coordinates.mjs";

const run = promisify(execFile);
const exportTitle = "Export bank copy";
const saveAsTitle = "Save Bank As";
const externalSourceTitle = "Open Bank";
const signedCopyTitle = "Save Signed Bank Copy";
const manualFolderTitle = "Select SC2 Bank Folder";
const managedBackupFolderTitle = "Choose Managed Backup Folder";
const backupCopyTitle = "Save Bank Backup Copy";
const dirtyOpenTitle = "Save changes before opening another bank?";
const dirtyCloseTitle = "Save changes before closing?";
const draftCloseTitle = "Discard changes and close?";
const mainWindowTitle = "StarBank Reloaded";
const dialogTimeout = 10_000;
const commandTimeout = 3_000;
const pollInterval = 100;
const outputLimit = 4_096;

async function xdotool(args, timeout = commandTimeout) {
  const { stdout } = await run("xdotool", args, {
    encoding: "utf8",
    killSignal: "SIGKILL",
    maxBuffer: outputLimit,
    timeout,
  });
  return stdout.trimEnd();
}

function titlePattern(title) {
  return `^${title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`;
}

async function requireFocus(window) {
  assert.equal(
    await xdotool(["getwindowfocus", "-f"]),
    window,
    "The GTK dialog lost focus.",
  );
}

async function focusDialog(title) {
  assert.equal(process.platform, "linux", "GTK dialog checks require Linux.");
  assert(process.env.DISPLAY, "Run the GTK dialog check under Xvfb.");
  const window = await waitForVisibleWindow(title);
  assert.equal(await xdotool(["getwindowname", window]), title);
  await xdotool(["windowfocus", "--sync", window]);
  await requireFocus(window);
  return window;
}

async function chooseGtkDestination(title, destination) {
  assert(isAbsolute(destination), "The fixture destination must be absolute.");
  assert(
    !["\0", "\t", "\n", "\r"].some((key) => destination.includes(key)),
    "The fixture path must be typed without keyboard control characters.",
  );
  await assert.rejects(lstat(destination), { code: "ENOENT" });
  await submitGtkPath(title, destination);
}

async function submitGtkPath(title, path, assertLocationText) {
  const window = await focusDialog(title);
  // Without a window argument, key and type send XTEST events to the focused chooser.
  await xdotool(["key", "--clearmodifiers", "ctrl+l", "ctrl+a"]);
  await xdotool(["type", "--clearmodifiers", "--", path]);
  if (assertLocationText) await assertLocationText(path);
  await requireFocus(window);
  await xdotool(["key", "--clearmodifiers", "Return"]);
}

/** Submits an unused fixture path in the real GTK Export Copy chooser. */
export function chooseGtkExportDestination(destination) {
  return chooseGtkDestination(exportTitle, destination);
}

/** Observes the exact owned output path before accepting the backup-copy chooser. */
export async function chooseGtkBackupCopyDestination(
  destination,
  assertLocationText,
) {
  assert(isAbsolute(destination), "The fixture destination must be absolute.");
  assert(
    !/\p{Cc}/u.test(destination),
    "The fixture path cannot contain control characters.",
  );
  assert.equal(
    typeof assertLocationText,
    "function",
    "A native Location observer is required.",
  );
  await assert.rejects(lstat(destination), { code: "ENOENT" });
  await submitGtkPath(backupCopyTitle, destination, assertLocationText);
}

/** Selects an existing synthetic bank in the real GTK external-signing chooser. */
export async function chooseGtkExternalSigningSource(
  source,
  assertLocationText,
) {
  assert(isAbsolute(source), "The fixture source must be absolute.");
  assert(
    !/\p{Cc}/u.test(source),
    "The fixture path must be typed without keyboard control characters.",
  );
  const info = await lstat(source);
  assert(
    info.isFile() && !info.isSymbolicLink(),
    "The fixture source must be an existing regular, non-symlink file.",
  );
  await submitGtkLocationPath(
    externalSourceTitle,
    source,
    assertLocationText,
    "external source",
  );
}

/** Selects an existing synthetic bank directory in the real GTK folder chooser. */
export function chooseGtkManualCollectionDirectory(
  directory,
  assertLocationText,
) {
  return chooseGtkDirectory(
    manualFolderTitle,
    directory,
    assertLocationText,
    "manual folder",
  );
}

/** Selects the owned empty backup folder using its distinct native chooser. */
export function chooseGtkManagedBackupDirectory(directory, assertLocationText) {
  return chooseGtkDirectory(
    managedBackupFolderTitle,
    directory,
    assertLocationText,
    "managed backup folder",
  );
}

async function chooseGtkDirectory(title, directory, assertLocationText, label) {
  assert(isAbsolute(directory), "The fixture directory must be absolute.");
  assert(
    !/\p{Cc}/u.test(directory),
    "The fixture path must be typed without keyboard control characters.",
  );
  const directoryPath = directory.replace(/\/+$/, "") || "/";
  const info = await lstat(directoryPath);
  assert(
    info.isDirectory() && !info.isSymbolicLink(),
    "The fixture directory must be an existing non-symlink directory.",
  );
  // GTK's inline completion presents a directory with a trailing separator.
  const locationText = directoryPath === "/" ? "/" : `${directoryPath}/`;
  await submitGtkLocationPath(title, locationText, assertLocationText, label);
}

async function submitGtkLocationPath(title, path, assertLocationText, label) {
  assert.equal(
    typeof assertLocationText,
    "function",
    "A native Location text observer is required.",
  );
  const window = await focusDialog(title);
  const stage = (message) => console.log(`Linux native ${label}: ${message}`);
  stage("focused before the slash shortcut.");
  // The GTK Location popup handler seeds its entry with the leading slash
  // and positions the caret after it.
  try {
    await xdotool(["key", "--clearmodifiers", "slash"]);
  } catch (shortcutError) {
    try {
      await xdotool(["keyup", "slash"]);
    } catch (releaseError) {
      throw new AggregateError(
        [shortcutError, releaseError],
        "GTK Slash input failed, and emergency key release also failed.",
      );
    }
    throw shortcutError;
  }
  stage("Complete Slash press/release sent before observing Location.");
  await assertLocationText("/");
  await requireFocus(window);
  stage("Slash confirmed. Typing the remaining path.");
  if (path.length > 1)
    await xdotool(["type", "--clearmodifiers", "--", path.slice(1)]);
  stage("Path typed. Checking Location.");
  await assertLocationText(path);
  await requireFocus(window);
  stage("exact path confirmed before Return.");
  await xdotool(["key", "--clearmodifiers", "Return"]);
  stage("Return sent.");
}

/** Submits an unused fixture path in the real GTK signed-copy chooser. */
export function chooseGtkSignedCopyDestination(destination) {
  return chooseGtkDestination(signedCopyTitle, destination);
}

function windowDisappearedDuringSearch(stderr) {
  if (typeof stderr !== "string") return false;
  const [error, opcode, resource, serial, currentSerial, end, ...extra] =
    stderr.split("\n");
  return (
    error ===
      "X Error of failed request:  BadWindow (invalid Window parameter)" &&
    (opcode === "  Major opcode of failed request:  20 (X_GetProperty)" ||
      opcode === "  Major opcode of failed request:  15 (X_QueryTree)" ||
      opcode ===
        "  Major opcode of failed request:  3 (X_GetWindowAttributes)") &&
    /^ {2}Resource id in failed request: {2}0x[0-9a-f]+$/.test(resource) &&
    /^ {2}Serial number of failed request: {2}[0-9]+$/.test(serial) &&
    /^ {2}Current serial number in output stream: {2}[0-9]+$/.test(
      currentSerial,
    ) &&
    end === "" &&
    extra.length === 0
  );
}

function retryableSearchFailure(error, command) {
  return (
    error?.cmd === command &&
    error.code === 1 &&
    error.killed === false &&
    error.signal === null &&
    error.stdout === "" &&
    (error.stderr === "" || windowDisappearedDuringSearch(error.stderr))
  );
}

/** Await one visible title match; observation failures never authorize input. */
export async function waitForVisibleWindow(
  title,
  { search = xdotool, now = () => performance.now(), pause = delay } = {},
) {
  const args = ["search", "--onlyvisible", "--name", titlePattern(title)];
  const command = ["xdotool", ...args].join(" ");
  const deadline = now() + dialogTimeout;
  let remaining = Math.floor(deadline - now());
  while (remaining > 0) {
    try {
      const window = await search(args, Math.min(commandTimeout, remaining));
      assert.match(
        window,
        /^[1-9][0-9]*$/,
        `Expected one visible ${title} dialog.`,
      );
      assert(Number(window) <= 0xffff_ffff, "Expected a uint32 X11 window ID.");
      if (now() < deadline) return window;
      break;
    } catch (error) {
      if (!retryableSearchFailure(error, command)) throw error;
    }
    remaining = Math.floor(deadline - now());
    if (remaining > 0) await pause(Math.min(pollInterval, remaining));
    remaining = Math.floor(deadline - now());
  }
  throw new Error(`The ${title} window did not appear.`);
}

export async function waitForWindowGone(
  title,
  {
    visibleOnly = false,
    search = xdotool,
    now = () => performance.now(),
    pause = delay,
  } = {},
) {
  const args = [
    "search",
    ...(visibleOnly ? ["--onlyvisible"] : []),
    "--name",
    titlePattern(title),
  ];
  const command = ["xdotool", ...args].join(" ");
  const deadline = now() + dialogTimeout;
  let remaining = Math.floor(deadline - now());
  while (remaining > 0) {
    try {
      await search(args, Math.min(commandTimeout, remaining));
    } catch (error) {
      if (!retryableSearchFailure(error, command)) throw error;
      if (error.stderr === "") {
        if (now() < deadline) return;
        break;
      }
      // A transient search failure is not proof of closure. Require a later
      // clean no-match observation within the original deadline.
    }
    remaining = Math.floor(deadline - now());
    if (remaining > 0) await pause(Math.min(pollInterval, remaining));
    remaining = Math.floor(deadline - now());
  }
  throw new Error(`The ${title} window did not close.`);
}

async function cancelGtkDestination(title) {
  await focusDialog(title);
  await xdotool(["key", "--clearmodifiers", "alt+c"]);
  // A native chooser hides before GTK finalizes its underlying X window.
  await waitForWindowGone(title, { visibleOnly: true });
}

export function cancelGtkExportCopy() {
  return cancelGtkDestination(exportTitle);
}

// These checks include hidden X windows and run after the editor has settled.
export function waitForGtkExportChooserReleased() {
  return waitForWindowGone(exportTitle);
}

export function waitForGtkSaveAsChooserReleased() {
  return waitForWindowGone(saveAsTitle);
}

export function waitForGtkExternalSourceChooserReleased() {
  return waitForWindowGone(externalSourceTitle);
}

export function waitForGtkSignedCopyChooserReleased() {
  return waitForWindowGone(signedCopyTitle);
}

export function waitForGtkManualFolderChooserReleased() {
  return waitForWindowGone(manualFolderTitle);
}

export function waitForGtkManagedBackupChooserReleased() {
  return waitForWindowGone(managedBackupFolderTitle);
}

export function waitForGtkBackupCopyChooserReleased() {
  return waitForWindowGone(backupCopyTitle);
}

export function cancelGtkBackupCopy() {
  return cancelGtkDestination(backupCopyTitle);
}

async function respondToGtkPrompt(title, ...keys) {
  await focusDialog(title);
  await xdotool(["key", "--clearmodifiers", ...keys]);
  await waitForWindowGone(title);
}

/** Cancels the real GTK manual-folder chooser and waits for release. */
export function cancelGtkManualFolderSelection() {
  return respondToGtkPrompt(manualFolderTitle, "Escape");
}

export function cancelGtkManagedBackupFolderSelection() {
  return respondToGtkPrompt(managedBackupFolderTitle, "Escape");
}

/** Cancels the real GTK dirty-document Open confirmation on the caller's Xvfb display. */
export function cancelGtkDirtyOpen() {
  return respondToGtkPrompt(dirtyOpenTitle, "Escape");
}

/** Discards through the real three-button GTK dirty-document confirmation. */
export function discardGtkDirtyOpen() {
  // On Noble's GTK 3.24.41 this RFD dialog focuses its first button, Save.
  // Tab moves to Discard in the Save, Discard, Cancel order and Space activates it.
  return respondToGtkPrompt(dirtyOpenTitle, "Tab", "space");
}

/** Selects Save on the GTK dirty-open prompt and supplies the new Save As path. */
export async function saveGtkDirtyOpenAs(destination) {
  // The exact three-button dialog on Noble's GTK 3.24.41 initially focuses Save.
  await respondToGtkPrompt(dirtyOpenTitle, "space");
  await chooseGtkDestination(saveAsTitle, destination);
}

export async function cancelGtkSaveAsOnOpen() {
  await respondToGtkPrompt(dirtyOpenTitle, "space");
  await cancelGtkDestination(saveAsTitle);
}

/** Focuses this fixture's exact main X11 window before accessibility checks. */
export function focusGtkMainWindow() {
  return focusDialog(mainWindowTitle);
}

async function requireMainWindow(window) {
  assert.equal(process.platform, "linux", "Native input checks require Linux.");
  assert(
    process.env.DISPLAY && !process.env.WAYLAND_DISPLAY,
    "Native input requires the isolated X11 display.",
  );
  assert.match(window, /^[1-9][0-9]*$/);
  assert.equal(
    await xdotool([
      "search",
      "--onlyvisible",
      "--name",
      titlePattern(mainWindowTitle),
    ]),
    window,
  );
  assert.equal(await xdotool(["getwindowname", window]), mainWindowTitle);
  await requireFocus(window);
}

async function admittedPoint(window, viewport, point) {
  await requireMainWindow(window);
  const geometry = parseX11Geometry(
    await xdotool(["getwindowgeometry", "--shell", window]),
    window,
  );
  return {
    geometry,
    translated: nativePointerPoint(viewport, geometry, point),
  };
}

async function requirePointer(window, translated) {
  const probe = process.env.STARBANK_TEST_X11_POINTER_PROBE;
  assert(
    typeof probe === "string" && isAbsolute(probe) && !/\p{Cc}/u.test(probe),
    "An explicit absolute native pointer probe is required.",
  );
  const info = await lstat(probe);
  assert(
    info.isFile() && !info.isSymbolicLink() && (info.mode & 0o111) !== 0,
    "The native pointer probe must be a regular non-symlink executable.",
  );
  // Unlike xdotool's WM_STATE client lookup, this proves the raw root child
  // and exact input focus even on our window-manager-free Xvfb display.
  const { stdout, stderr } = await run(probe, [window], {
    encoding: "utf8",
    killSignal: "SIGKILL",
    maxBuffer: outputLimit,
    timeout: commandTimeout,
  });
  assert.equal(stderr, "");
  const after = await lstat(probe);
  for (const field of ["dev", "ino", "size", "mode", "mtimeMs", "ctimeMs"])
    assert.equal(after[field], info[field], "The pointer probe changed.");
  const pointer = parseX11Pointer(stdout);
  assert.equal(pointer.x, translated.rootX);
  assert.equal(pointer.y, translated.rootY);
  assert.equal(pointer.screen, translated.screen);
  assert.equal(
    pointer.window,
    window,
    "The physical pointer must belong to the owned main window.",
  );
}

/** Move the X11 pointer, refusing scaled/decorated or rebound window coordinates. */
export async function moveGtkMainWindowPointer(window, viewport, point) {
  const before = await admittedPoint(window, viewport, point);
  // Prior coordinates only distinguish a no-distance move. They grant no
  // window authority; requirePointer admits the resulting raw root child.
  const prior = parseX11Pointer(await xdotool(["getmouselocation", "--shell"]));
  await xdotool([
    "mousemove",
    "--window",
    window,
    String(point.x),
    String(point.y),
  ]);
  assert.deepEqual(await admittedPoint(window, viewport, point), before);
  await requirePointer(window, before.translated);
  return {
    moved:
      prior.x !== before.translated.rootX ||
      prior.y !== before.translated.rootY ||
      prior.screen !== before.translated.screen,
  };
}

/** Release only the fixture's primary button after a failed complete click. */
export async function releaseGtkMainWindowPrimary(window) {
  await requireMainWindow(window);
  await xdotool(["mouseup", "1"]);
}

/** A single complete XTEST click at the already verified physical pointer. */
export async function clickGtkMainWindowPrimary(window, viewport, point) {
  const before = await admittedPoint(window, viewport, point);
  await requirePointer(window, before.translated);
  try {
    // A fresh invocation without --window or a window stack uses XTEST.
    await xdotool(["click", "--clearmodifiers", "1"]);
    assert.deepEqual(await admittedPoint(window, viewport, point), before);
    await requirePointer(window, before.translated);
  } catch (clickError) {
    try {
      await releaseGtkMainWindowPrimary(window);
    } catch (releaseError) {
      throw new AggregateError(
        [clickError, releaseError],
        "Native click and emergency release failed.",
      );
    }
    throw clickError;
  }
}

/** Complete native forward Tab, preserving the same key as the WebDriver case. */
export async function pressGtkMainWindowTab(window) {
  await requireMainWindow(window);
  try {
    await xdotool(["key", "--clearmodifiers", "Tab"]);
  } catch (keyError) {
    try {
      await xdotool(["keyup", "Tab"]);
    } catch (releaseError) {
      throw new AggregateError(
        [keyError, releaseError],
        "Native Tab and emergency release failed.",
      );
    }
    throw keyError;
  }
}

/** Sends one complete X11 Shift+Tab chord to the already focused fixture window. */
export async function pressGtkMainWindowShiftTab(window) {
  assert.equal(process.platform, "linux", "GTK input checks require Linux.");
  assert(process.env.DISPLAY, "Run the GTK input check under Xvfb.");
  assert.match(
    window,
    /^[1-9][0-9]*$/,
    "Expected the fixture's main X11 window.",
  );
  assert.equal(await xdotool(["getwindowname", window]), mainWindowTitle);
  await requireFocus(window);
  try {
    // With no window argument, xdotool uses XTEST on the focused window.
    await xdotool(["key", "--clearmodifiers", "Shift_L+Tab"]);
  } catch (shortcutError) {
    try {
      await xdotool(["keyup", "Tab", "Shift_L"]);
    } catch (releaseError) {
      throw new AggregateError(
        [shortcutError, releaseError],
        "GTK Shift+Tab input failed, and emergency key release also failed.",
      );
    }
    throw shortcutError;
  }
}

/** Sends ICCCM WM_DELETE_WINDOW to this fixture's exact main X11 window. */
export async function requestGtkWindowClose(sender, expectedWindow) {
  const window = await focusDialog(mainWindowTitle);
  if (expectedWindow !== undefined) assert.equal(window, expectedWindow);
  await run(sender, [window], {
    encoding: "utf8",
    killSignal: "SIGKILL",
    maxBuffer: outputLimit,
    timeout: commandTimeout,
  });
  return window;
}

export function cancelGtkDirtyClose() {
  return respondToGtkPrompt(dirtyCloseTitle, "Escape");
}

export async function discardGtkDirtyClose() {
  await respondToGtkPrompt(dirtyCloseTitle, "Tab", "space");
  await waitForWindowGone(mainWindowTitle);
}

export function cancelGtkDraftClose() {
  return respondToGtkPrompt(draftCloseTitle, "Escape");
}

export async function discardGtkDraftClose() {
  // GTK 3.24.41's stock OK/Cancel dialog uses _OK in the fixture's C.UTF-8 locale.
  await respondToGtkPrompt(draftCloseTitle, "alt+o");
  await waitForWindowGone(mainWindowTitle);
}

export async function cancelGtkSaveAsOnClose() {
  await respondToGtkPrompt(dirtyCloseTitle, "space");
  await cancelGtkDestination(saveAsTitle);
}

export async function saveGtkDirtyCloseAs(destination) {
  await respondToGtkPrompt(dirtyCloseTitle, "space");
  await chooseGtkDestination(saveAsTitle, destination);
  await waitForWindowGone(mainWindowTitle);
}
