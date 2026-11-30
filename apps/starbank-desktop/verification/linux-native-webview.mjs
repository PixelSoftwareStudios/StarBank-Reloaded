import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  lstat,
  mkdir,
  mkdtemp,
  mkdtempDisposable,
  readdir,
  readFile,
  rename,
  rm,
  writeFile,
} from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { verifyAccountScopes } from "./linux-account-scope.mjs";
import {
  verifyAppearancePreferences,
  verifySystemDarkPreference,
} from "./linux-appearance.mjs";
import {
  prepareBackupCopyFixture,
  verifyInstalledBackupCopy,
} from "./linux-backup-copy.mjs";
import {
  verifyBackupPreferencesRestart,
  verifyBackupPreferencesSelection,
} from "./linux-backup-preferences.mjs";
import { verifyClipboardXml } from "./linux-clipboard.mjs";
import { verifyExternalSigning } from "./linux-external-signing.mjs";
import {
  cancelGtkBackupCopy,
  cancelGtkDirtyClose,
  cancelGtkDirtyOpen,
  cancelGtkDraftClose,
  cancelGtkExportCopy,
  cancelGtkManagedBackupFolderSelection,
  cancelGtkManualFolderSelection,
  cancelGtkSaveAsOnClose,
  cancelGtkSaveAsOnOpen,
  chooseGtkBackupCopyDestination,
  chooseGtkExportDestination,
  chooseGtkExternalSigningSource,
  chooseGtkManagedBackupDirectory,
  chooseGtkManualCollectionDirectory,
  chooseGtkSignedCopyDestination,
  discardGtkDirtyClose,
  discardGtkDirtyOpen,
  discardGtkDraftClose,
  focusGtkMainWindow,
  requestGtkWindowClose,
  saveGtkDirtyCloseAs,
  saveGtkDirtyOpenAs,
  waitForGtkBackupCopyChooserReleased,
  waitForGtkExportChooserReleased,
  waitForGtkExternalSourceChooserReleased,
  waitForGtkManagedBackupChooserReleased,
  waitForGtkManualFolderChooserReleased,
  waitForGtkSaveAsChooserReleased,
  waitForGtkSignedCopyChooserReleased,
  waitForWindowGone,
} from "./linux-gtk-dialog.mjs";
import { verifyNativeLayout } from "./linux-layout.mjs";
import {
  verifyAutomaticInventoryMode,
  verifyManualRootSelection,
  verifyMissingManualCollectionRecovery,
  verifyRestoredManualCollection,
} from "./linux-manual-root.mjs";
import { verifySaveMenu, verifyToolsMenu } from "./linux-menus.mjs";
import { verifyQueuedOpenFailure } from "./linux-queued-open-failure.mjs";
import { verifyRawEditing } from "./linux-raw-editor.mjs";
import {
  verifySidebarLayout,
  verifySidebarPointerLayout,
} from "./linux-sidebar-layout.mjs";
import { verifyHeaderTooltips } from "./linux-tooltips.mjs";

const loopback = "127.0.0.1";
const commandTimeout = 5_000;
const startupTimeout = 25_000;
const uiTimeout = 10_000;
const cleanupTimeout = 2_000;
const pollInterval = 100;
const failureItemLimit = 8;
const failureTextLimit = 1_000;
const clipboardReadLimit = 4_096;
const accessibilityOutputLimit = 4_096;
const execFileAsync = promisify(execFile);
const elementKey = "element-6066-11e4-a52e-4f735466cecf";
const controlKey = "\uE009";
const backspaceKey = "\uE003";

async function reservePort() {
  const socket = createServer();
  await new Promise((ready, reject) => {
    socket.once("error", reject);
    socket.listen(0, loopback, ready);
  });
  return {
    port: socket.address().port,
    release: () =>
      new Promise((done, reject) => {
        socket.close((error) => (error ? reject(error) : done()));
      }),
  };
}

async function startDriver(environment) {
  const proxy = await reservePort();
  const native = await reservePort().catch(async (error) => {
    await proxy.release();
    throw error;
  });
  await Promise.all([proxy.release(), native.release()]);
  const child = spawn(
    "tauri-driver",
    [
      `--port=${proxy.port}`,
      `--native-port=${native.port}`,
      `--native-host=${loopback}`,
    ],
    { detached: true, env: environment, stdio: "inherit" },
  );
  let exitReason;
  const exited = new Promise((done) => {
    function recordExit(reason) {
      exitReason = reason;
      done(reason);
    }
    child.once("exit", (code, signal) => recordExit(`exit ${code ?? signal}`));
    child.once("error", (error) => recordExit(error.message));
  });
  return {
    child,
    exited,
    origin: `http://${loopback}:${proxy.port}`,
    get exitReason() {
      return exitReason;
    },
  };
}

function signalDriverGroup(child, signal) {
  if (!child.pid) return;
  try {
    process.kill(-child.pid, signal);
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  }
}

async function stopDriver({ child, exited }) {
  child.kill("SIGTERM");
  const stopped = await Promise.race([
    exited,
    delay(cleanupTimeout, undefined, { ref: false }),
  ]);
  // Stop any group member left behind if the wrapper or session exited early.
  signalDriverGroup(child, "SIGKILL");
  if (stopped === undefined) {
    const killed = await Promise.race([exited, delay(cleanupTimeout)]);
    assert(killed !== undefined, "The owned WebDriver process did not exit.");
  }
}

async function request(origin, path, method = "GET", body, timeout) {
  const response = await fetch(`${origin}${path}`, {
    method,
    headers:
      body === undefined ? undefined : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(timeout ?? commandTimeout),
  });
  const { value } = await response.json();
  if (!response.ok || value?.error) {
    throw new Error(`${method} ${path}: ${value?.message ?? response.status}`);
  }
  return value;
}

async function waitFor(description, read, timeout = uiTimeout) {
  const deadline = performance.now() + timeout;
  do {
    const result = await read();
    if (result) return result;
    await delay(pollInterval);
  } while (performance.now() < deadline);
  throw new Error(`Timed out waiting for ${description}.`);
}

async function waitForDriver(driver) {
  await waitFor(
    "tauri-driver and WebKitWebDriver to be ready",
    async () => {
      if (driver.exitReason) {
        throw new Error(
          `tauri-driver stopped during startup: ${driver.exitReason}`,
        );
      }
      try {
        return (await request(driver.origin, "/status", "GET", undefined, 500))
          .ready;
      } catch {
        return false;
      }
    },
    startupTimeout,
  );
}

async function reportFailureState(origin, session) {
  try {
    const state = await request(
      origin,
      `${session}/execute/sync`,
      "POST",
      {
        script: `const [itemLimit, textLimit] = arguments;
        return {
          url: location.href.slice(0, textLimit),
          headings: Array.from(document.querySelectorAll("h1")).slice(0, itemLimit)
            .map((node) => node.textContent.slice(0, textLimit)),
          statuses: Array.from(document.querySelectorAll('[role="status"]')).slice(0, itemLimit)
            .map((node) => node.textContent.slice(0, textLimit)),
          selectedTabs: Array.from(document.querySelectorAll('[role="tab"][aria-selected="true"]')).slice(0, itemLimit)
            .map((node) => node.textContent.slice(0, textLimit)),
          fields: Array.from(document.querySelectorAll('table input[type="text"]')).slice(0, itemLimit)
            .map((node) => ({label: node.getAttribute("aria-label"), value: node.value.slice(0, textLimit),
              readOnly: node.readOnly, visible: node.getClientRects().length > 0,
              invalid: node.getAttribute("aria-invalid")})),
          queue: document.querySelector('aside[aria-label="File open requests"]')?.textContent.slice(0, textLimit),
          focused: document.activeElement?.getAttribute("aria-label"),
          documentFocused: document.hasFocus()
        };`,
        args: [failureItemLimit, failureTextLimit],
      },
      cleanupTimeout,
    );
    console.error("Synthetic native UI failure state:", JSON.stringify(state));
  } catch {
    console.error("Synthetic native UI failure state was unavailable.");
  }
}

const queue = 'aside[aria-label="File open requests"]';
const gold = 'table input[aria-label="Gold value"]';
const xml = '[aria-label="Bank XML"]';
const settingsCheckbox =
  'section[aria-label="Settings"] input[type="checkbox"]';
const autoResignLabel = "Auto re-sign banks on save";
const dirtyStatus = "Unsaved changes in 1 section";
const clipboardStatus = "Copied bank XML.";
const clipboardDialogTitle = "Copy bank XML";
const preparedXmlField = 'textarea[aria-label="Prepared bank XML"]';

function editorControls(command) {
  const evaluate = (script, ...args) =>
    command("/execute/sync", "POST", { script, args });
  const content = (selector) =>
    evaluate(
      "return document.querySelector(arguments[0])?.textContent.trim() ?? null;",
      selector,
    );
  const tableValue = () =>
    evaluate(
      "return document.querySelector(arguments[0])?.value ?? null;",
      gold,
    );
  const findControl = (selector, name, checked = null) =>
    evaluate(
      `
      const [selector, name, checked] = arguments;
      return Array.from(document.querySelectorAll(selector)).find((element) =>
        element.getClientRects().length > 0 && !element.matches(":disabled") &&
        element.getAttribute("aria-disabled") !== "true" &&
        !element.hasAttribute("data-disabled") &&
        (name === null || (element.labels?.[0]?.textContent ?? element.textContent).trim() === name) &&
        (checked === null || element.checked === checked)
      ) ?? null;
    `,
      selector,
      name,
      checked,
    );
  async function control(selector, name) {
    const element = await waitFor(name ?? selector, () =>
      findControl(selector, name),
    );
    assert.equal(
      typeof element[elementKey],
      "string",
      "Missing WebDriver element ID",
    );
    return element[elementKey];
  }
  async function click(selector, name) {
    await command(
      `/element/${await control(selector, name)}/click`,
      "POST",
      {},
    );
  }
  const clickButton = (name) => click("button", name);
  const clickTab = (name) => click('button[role="tab"]', name);
  const queuedName = (name) => content(`${queue} p[title="${name}"]`);
  async function stageGold(value, { hasQueuedOpen = true } = {}) {
    const field = await control(gold, null);
    await command(`/element/${field}/click`, "POST", {});
    await command("/actions", "POST", {
      actions: [
        {
          type: "key",
          id: "table-keyboard",
          actions: [
            { type: "keyDown", value: controlKey },
            { type: "keyDown", value: "a" },
            { type: "keyUp", value: "a" },
            { type: "keyUp", value: controlKey },
            { type: "keyDown", value: backspaceKey },
            { type: "keyUp", value: backspaceKey },
          ],
        },
      ],
    });
    await waitFor("the focused Table draft to be cleared", () =>
      evaluate(
        `const field = document.querySelector(arguments[0]);
        return document.activeElement === field && field?.value === "" &&
          field.hasAttribute("data-table-draft");`,
        gold,
      ),
    );
    await command(`/element/${field}/value`, "POST", { text: value });
    await waitFor("a staged Table edit with guarded navigation", () =>
      evaluate(
        `const [queue, gold, value, hasQueuedOpen] = arguments;
        const open = Array.from(document.querySelectorAll(queue + " button"))
          .find((button) => button.textContent.trim() === "Open");
        const field = document.querySelector(gold);
        const navigationGuarded = hasQueuedOpen ? open?.disabled === true : open === undefined;
        return navigationGuarded && field?.value === value &&
          field.hasAttribute("data-table-draft");`,
        queue,
        gold,
        value,
        hasQueuedOpen,
      ),
    );
  }

  async function applyGold() {
    await clickButton("Apply edits");
    await waitFor(
      "the accepted, dirty edit",
      async () =>
        (await content(".editor-draft-actions")) === null &&
        (await content(".editor-dirty-status")) === dirtyStatus,
    );
  }

  async function openInitialBank(name, value, additionalRequests = 0) {
    await waitFor(
      "the packaged welcome screen",
      async () => (await content(".editor-welcome h1")) === "StarBank Reloaded",
    );
    const location = new URL(await command("/url"));
    assert.equal(location.protocol, "tauri:");
    assert.equal(location.host, "localhost");
    const label = additionalRequests
      ? `${name} (${additionalRequests} more)`
      : name;
    await waitFor(
      "the initial queued bank",
      async () => (await queuedName(name)) === label,
    );
    await click(`${queue} button`, "Open");
    await waitFor(
      "the initial native Table projection",
      async () =>
        (await content(".document-editor h1")) === name &&
        (await tableValue()) === value,
    );
  }

  async function disableAutoResign() {
    await click('button[aria-label="Settings"]', null);
    await waitFor(
      "the enabled auto re-sign setting with its default value",
      () => findControl(settingsCheckbox, autoResignLabel, true),
    );
    await click(settingsCheckbox, autoResignLabel);
    await waitFor("the confirmed unchecked auto re-sign setting", () =>
      findControl(settingsCheckbox, autoResignLabel, false),
    );
    await clickButton("Back to editor");
  }

  const hasHistory = () =>
    evaluate(`return Array.from(document.querySelectorAll(".document-editor button"))
      .some((button) => ["Undo", "Redo"].includes(button.textContent.trim()));`);

  return {
    evaluate,
    content,
    tableValue,
    findControl,
    click,
    clickButton,
    clickTab,
    queuedName,
    stageGold,
    applyGold,
    openInitialBank,
    disableAutoResign,
    hasHistory,
  };
}

async function verifyEditor(
  command,
  {
    first,
    firstPath,
    second,
    third,
    assertInputsUnchanged,
    exportCopy,
    saveCopy,
    closeSender,
    assertClipboard,
    assertAccessible,
  },
) {
  const {
    evaluate,
    content,
    tableValue,
    findControl,
    click,
    clickButton,
    clickTab,
    queuedName,
    stageGold,
    applyGold,
    openInitialBank,
    disableAutoResign,
    hasHistory,
  } = editorControls(command);
  const secondQueued = `${second} (1 more)`;
  const dirtyBankAndQueueRetained = async () =>
    (await content(".document-editor h1")) === first &&
    (await content(".editor-dirty-status")) === dirtyStatus &&
    (await content(xml))?.includes('int="1234"') &&
    (await queuedName(second)) === secondQueued;

  async function verifyCopy() {
    const observeCopy = () =>
      evaluate(
        `const [success, fieldSelector] = arguments;
        const status = document.querySelector(".editor-status");
        const actionText = Array.from(status?.childNodes ?? [])
          .filter((node) => node.nodeType === Node.TEXT_NODE)
          .map((node) => node.textContent).join("").trim();
        const dialogs = document.querySelectorAll("dialog[open]");
        const dialog = dialogs[0];
        const title = document.getElementById(dialog?.getAttribute("aria-labelledby") ?? "");
        const field = dialog?.querySelector(fieldSelector);
        return {
          copied: actionText === success,
          dialogCount: dialogs.length,
          title: title?.textContent.trim() ?? null,
          instructions: dialog?.querySelector('[role="status"]')?.textContent.trim() ?? null,
          prepared: field?.getClientRects().length
            ? { readOnly: field.readOnly, value: field.value }
            : null,
        };`,
        clipboardStatus,
        preparedXmlField,
      );
    const before = await observeCopy();
    assert.equal(before.copied, false, "Copy success must be fresh.");
    assert.equal(before.dialogCount, 0, "Copy must start without a modal.");
    await click('button[aria-label="More save options"]', null);
    await click('[role="menuitem"]', "Copy bank XML to clipboard");
    const observed = await waitFor("a native Copy outcome", async () => {
      const outcome = await observeCopy();
      return outcome.copied || outcome.dialogCount > 0 ? outcome : null;
    });
    if (observed.copied) {
      assert.equal(
        observed.dialogCount,
        0,
        "Copy reported success and opened a dialog.",
      );
      await assertClipboard();
    } else {
      assert.equal(observed.dialogCount, 1);
      assert.equal(observed.title, clipboardDialogTitle);
      assert.equal(observed.instructions, "Select and copy the prepared XML.");
      assert.deepEqual(observed.prepared, {
        readOnly: true,
        value: bank("1234").toString("utf8"),
      });
      await click("dialog[open] button", "Close");
      await waitFor("removal of the prepared XML dialog", () =>
        evaluate(
          `return !Array.from(document.querySelectorAll("dialog")).some((dialog) =>
          document.getElementById(dialog.getAttribute("aria-labelledby"))?.textContent.trim() === arguments[0]
        );`,
          clipboardDialogTitle,
        ),
      );
    }
    await waitFor(
      "the dirty bank and queue after Copy",
      dirtyBankAndQueueRetained,
    );
    await assertInputsUnchanged();
    console.log(
      `Linux native Copy: ${observed.copied ? "Copy action confirmed" : "exact prepared XML shown in the read-only fallback"}.`,
    );
  }

  await openInitialBank(first, "001", 2);
  await focusGtkMainWindow();
  await verifySaveMenu({
    command,
    waitFor,
    controls: editorControls(command),
    assertInputsUnchanged,
  });
  await verifyToolsMenu({
    command,
    waitFor,
    controls: editorControls(command),
    assertInputsUnchanged,
  });
  await click(gold, null);
  await waitFor("the focused native Table field", () =>
    evaluate(
      "return document.activeElement === document.querySelector(arguments[0]);",
      gold,
    ),
  );
  await assertAccessible("Gold value", "single-line", "001");
  await verifyRawEditing({
    command,
    waitFor,
    controls: editorControls(command),
    openingXml: bank("001").toString("utf8"),
    editedXml: bank("4321").toString("utf8"),
    assertInputsUnchanged,
    expectedQueue: { name: second, label: secondQueued },
    assertAccessible,
  });
  await waitFor(
    "the second queued bank before editing",
    async () =>
      (await queuedName(second)) === secondQueued &&
      (await findControl(`${queue} button`, "Open")),
  );

  await stageGold("1,234");
  assert.equal(await queuedName(second), secondQueued);
  await applyGold();
  await verifyNativeLayout({
    command,
    waitFor,
    controls: editorControls(command),
    expectedPath: firstPath,
    assertInputsUnchanged,
  });
  await verifyHeaderTooltips({
    command,
    waitFor,
    controls: editorControls(command),
    assertInputsUnchanged,
  });
  await clickTab("Raw View");
  await waitFor("normalized value in the native Raw projection", async () =>
    (await content(xml))?.includes('int="1234"'),
  );
  await verifyCopy();
  await click('button[aria-label="More save options"]', null);
  await click('[role="menuitem"]', "Export copy…");
  await cancelGtkExportCopy();
  await waitFor(
    "the usable dirty editor after Export chooser Cancel",
    async () =>
      (await dirtyBankAndQueueRetained()) &&
      (await findControl("button", "Undo")),
  );
  await assertInputsUnchanged();
  await waitForGtkExportChooserReleased();
  await click('button[aria-label="More save options"]', null);
  await click('[role="menuitem"]', "Export copy…");
  await exportCopy();
  await waitFor(
    "a verified export receipt with the dirty document retained",
    async () =>
      (await content(".editor-status"))?.includes("Exported Copy.sc2bank.") &&
      (await dirtyBankAndQueueRetained()) &&
      (await findControl("button", "Undo")),
  );
  await waitForGtkExportChooserReleased();
  await click(`${queue} button`, "Open");
  await cancelGtkDirtyOpen();
  await waitFor(
    "the dirty document and enabled queued Open after native Cancel",
    async () =>
      (await dirtyBankAndQueueRetained()) &&
      (await findControl(`${queue} button`, "Open")),
  );
  await clickButton("Undo");
  await waitFor(
    "the original clean revision",
    async () =>
      (await content(xml))?.includes('int="001"') &&
      (await content(".editor-dirty-status")) === null,
  );
  await clickButton("Redo");
  await waitFor(
    "the dirty revision restored by Redo",
    dirtyBankAndQueueRetained,
  );
  await click(`${queue} button`, "Open");
  await discardGtkDirtyOpen();
  await waitFor(
    "the second native document after Discard",
    async () => (await content(".document-editor h1")) === second,
  );
  await clickTab("Table View");
  await waitFor(
    "the second clean native Table projection with the third bank queued",
    async () =>
      (await tableValue()) === "007" &&
      (await content(".editor-dirty-status")) === null &&
      (await queuedName(third)) === third,
  );

  await disableAutoResign();
  await waitFor(
    "the second Table projection after Settings",
    async () =>
      (await content(".document-editor h1")) === second &&
      (await tableValue()) === "007" &&
      (await queuedName(third)) === third,
  );

  await stageGold("2,345");
  await applyGold();
  await clickTab("Raw View");
  await waitFor("normalized second bank before Save As", async () =>
    (await content(xml))?.includes('int="2345"'),
  );
  await click(`${queue} button`, "Open");
  await cancelGtkSaveAsOnOpen();
  await waitFor(
    "the usable dirty bank and queue after Save As chooser Cancel",
    async () =>
      (await content(".document-editor h1")) === second &&
      (await content(".editor-dirty-status")) === dirtyStatus &&
      (await content(xml))?.includes('int="2345"') &&
      (await queuedName(third)) === third &&
      (await findControl("button", "Undo")) &&
      (await findControl(`${queue} button`, "Open")),
  );
  await assertInputsUnchanged();
  await waitForGtkSaveAsChooserReleased();
  await click(`${queue} button`, "Open");
  await saveCopy();
  await waitFor(
    "the third native document after Save As",
    async () => (await content(".document-editor h1")) === third,
  );
  await clickTab("Table View");
  await waitFor(
    "the third clean native Table projection and empty queue",
    async () =>
      (await tableValue()) === "008" &&
      (await content(".editor-dirty-status")) === null &&
      (await content(queue)) === null &&
      (await findControl(gold, null)),
  );
  assert.equal(await hasHistory(), false);
  await waitForGtkSaveAsChooserReleased();
  console.log(
    "Linux native Export Copy and Save As chooser X windows released after Cancel and Accept.",
  );
  await stageGold("3,456", { hasQueuedOpen: false });
  await applyGold();
  await clickTab("Raw View");
  await waitFor("the third dirty revision before closing", async () =>
    (await content(xml))?.includes('int="3456"'),
  );
  const mainWindow = await requestGtkWindowClose(closeSender);
  await cancelGtkDirtyClose();
  await waitFor(
    "the usable dirty editor after native close Cancel",
    async () =>
      (await content(".document-editor h1")) === third &&
      (await content(".editor-dirty-status")) === dirtyStatus &&
      (await content(xml))?.includes('int="3456"') &&
      (await findControl("button", "Undo")),
  );
  await requestGtkWindowClose(closeSender, mainWindow);
  await discardGtkDirtyClose();
}

async function verifyDraftClose(
  command,
  { name, closeSender, scratch, assertInputsUnchanged },
) {
  const {
    clickButton,
    content,
    findControl,
    hasHistory,
    openInitialBank,
    stageGold,
    tableValue,
  } = editorControls(command);
  const cleanOpening = async () =>
    (await content(".document-editor h1")) === name &&
    (await content(".editor-dirty-status")) === null &&
    !(await hasHistory());
  const retainedDraft = async (value) =>
    (await cleanOpening()) &&
    (await tableValue()) === value &&
    (await content(".editor-draft-actions [role=status]")) ===
      "Unapplied Table View changes" &&
    (await findControl("button", "Apply edits"));

  await openInitialBank(name, "009");
  assert(await cleanOpening());
  await stageGold("4,567", { hasQueuedOpen: false });
  await waitFor("the valid unapplied Table draft", () =>
    retainedDraft("4,567"),
  );
  const mainWindow = await requestGtkWindowClose(closeSender);
  await cancelGtkDraftClose();
  await waitFor("the same usable Table draft after close Cancel", () =>
    retainedDraft("4,567"),
  );
  await assertInputsUnchanged();

  await clickButton("Discard draft");
  await waitFor(
    "the unchanged canonical Table value after dropping the draft",
    async () =>
      (await cleanOpening()) &&
      (await tableValue()) === "009" &&
      (await content(".editor-draft-actions")) === null,
  );
  await stageGold("5,678", { hasQueuedOpen: false });
  await waitFor("the second valid unapplied Table draft", () =>
    retainedDraft("5,678"),
  );
  await requestGtkWindowClose(closeSender, mainWindow);
  await discardGtkDraftClose();
  assert.deepEqual(
    (await readdir(scratch)).filter((entry) => /\.sc2bank$/i.test(entry)),
    [name],
  );
}

async function verifySaveAsOnClose(
  command,
  { name, closeSender, scratch, assertInputsUnchanged },
) {
  const {
    applyGold,
    click,
    clickButton,
    clickTab,
    content,
    findControl,
    openInitialBank,
    stageGold,
    tableValue,
  } = editorControls(command);
  const destination = join(scratch, "Close Saved.sc2bank");
  const retainedDirtyBank = async () =>
    (await content(".document-editor h1")) === name &&
    (await content(".editor-dirty-status")) === dirtyStatus &&
    (await content(xml))?.includes('int="6789"') &&
    (await findControl("button", "Undo"));

  await openInitialBank(name, "010");
  await click('button[aria-label="Settings"]', null);
  await waitFor("the persisted auto re-sign preference after restart", () =>
    findControl(settingsCheckbox, autoResignLabel, false),
  );
  await clickButton("Back to editor");
  await waitFor(
    "the opening Table value after Settings",
    async () =>
      (await content(".document-editor h1")) === name &&
      (await tableValue()) === "010",
  );
  await stageGold("6,789", { hasQueuedOpen: false });
  await applyGold();
  await clickTab("Raw View");
  await waitFor(
    "the dirty Raw projection before close Save As",
    retainedDirtyBank,
  );
  const mainWindow = await requestGtkWindowClose(closeSender);
  await cancelGtkSaveAsOnClose();
  await waitFor(
    "the same usable dirty bank after Save As chooser Cancel",
    retainedDirtyBank,
  );
  await assertInputsUnchanged();
  await assert.rejects(readFile(destination), { code: "ENOENT" });
  await waitForGtkSaveAsChooserReleased();

  await requestGtkWindowClose(closeSender, mainWindow);
  await saveGtkDirtyCloseAs(destination);
  assert.deepEqual(await readFile(destination), bank("6789"));
}

function bank(value) {
  return Buffer.from(
    `<Bank version="1"><Section name="Player"><Key name="Gold"><Value int="${value}"/></Key></Section></Bank>`,
  );
}

export async function withNativeSession(
  application,
  scenario,
  inputs,
  verify,
  { configHome, applicationArgumentsPrefix = [] } = {},
) {
  const scratch = await mkdtemp(join(tmpdir(), "starbank-linux-webview-"));
  let driver;
  let session;
  let verificationError;
  async function assertInputsUnchanged() {
    for (const [name, bytes] of inputs)
      assert.deepEqual(await readFile(join(scratch, name)), bytes);
  }
  try {
    const environment = {
      ...process.env,
      GTK_USE_PORTAL: "0",
      G_DEBUG: "fatal-criticals",
      LC_ALL: "C.UTF-8",
    };
    for (const directory of ["CONFIG", "CACHE", "DATA"]) {
      const path =
        directory === "CONFIG" && configHome
          ? configHome
          : join(scratch, directory.toLowerCase());
      await mkdir(path, { recursive: true });
      environment[`XDG_${directory}_HOME`] = path;
    }
    for (const [name, bytes] of inputs)
      await writeFile(join(scratch, name), bytes);
    driver = await startDriver(environment);
    await waitForDriver(driver);
    const sessionStartedAt = performance.now();
    const { sessionId, capabilities } = await request(
      driver.origin,
      "/session",
      "POST",
      {
        capabilities: {
          alwaysMatch: {
            "tauri:options": {
              application,
              args: [
                ...applicationArgumentsPrefix,
                ...inputs.map(([name]) => join(scratch, name)),
              ],
            },
          },
        },
      },
      startupTimeout,
    );
    const sessionCreatedAt = performance.now();
    assert(
      typeof sessionId === "string" && sessionId.length > 0,
      "Missing WebDriver session ID",
    );
    session = `/session/${encodeURIComponent(sessionId)}`;
    console.log(
      `Linux native WebView (${scenario}): ${capabilities.browserName} ${capabilities.browserVersion}`,
    );
    await verify(
      (path, method, body) =>
        request(driver.origin, session + path, method, body),
      {
        scratch,
        assertInputsUnchanged,
        sessionStartedAt,
        sessionCreatedAt,
        capabilities,
      },
    );
    await assertInputsUnchanged();
  } catch (error) {
    verificationError = error;
    if (driver && session) await reportFailureState(driver.origin, session);
  }
  const cleanupErrors = [];
  for (const cleanup of [
    () =>
      session &&
      request(driver.origin, session, "DELETE", undefined, cleanupTimeout),
    () => driver && stopDriver(driver),
    () => rm(scratch, { recursive: true, force: true }),
  ]) {
    try {
      await cleanup();
    } catch (error) {
      cleanupErrors.push(error);
    }
  }
  if (cleanupErrors.length > 0) {
    const errors = verificationError
      ? [verificationError, ...cleanupErrors]
      : cleanupErrors;
    throw new AggregateError(
      errors,
      `Linux native WebView cleanup failed for ${scenario}.`,
    );
  }
  if (verificationError) {
    throw new Error(
      `Linux native WebView verification failed for ${scenario}.`,
      { cause: verificationError },
    );
  }
}

async function run(
  application,
  closeSender,
  clipboardReader,
  accessibilityProbe,
  cli,
) {
  async function assertGtkLocation(option, text) {
    const { stdout } = await execFileAsync(accessibilityProbe, [option, text], {
      encoding: "utf8",
      killSignal: "SIGKILL",
      maxBuffer: accessibilityOutputLimit,
      timeout: commandTimeout,
    });
    console.log(stdout.trim());
  }
  await using sharedConfig = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-preferences-"),
  );
  const first = "First responsive layout.SC2Bank";
  const second = "Second.SC2Bank";
  const third = "Third.SC2Bank";
  const inputs = [
    [first, bank("001")],
    [second, bank("007")],
    [third, bank("008")],
  ];
  await withNativeSession(
    application,
    "editing and navigation",
    inputs,
    async (command, { scratch, assertInputsUnchanged }) => {
      const exportDestination = join(scratch, "Copy.sc2bank");
      const saveDestination = join(scratch, "Saved.sc2bank");
      const expectedExport = bank("1234");
      await verifyEditor(command, {
        first,
        firstPath: join(scratch, first),
        second,
        third,
        closeSender,
        assertInputsUnchanged,
        async assertAccessible(name, lines, text) {
          await execFileAsync(accessibilityProbe, [name, lines, text], {
            encoding: "utf8",
            killSignal: "SIGKILL",
            maxBuffer: accessibilityOutputLimit,
            timeout: commandTimeout,
          });
          console.log(
            `Linux native AT-SPI: focused ${name} states and exact text verified.`,
          );
        },
        async assertClipboard() {
          const { stdout } = await execFileAsync(clipboardReader, [], {
            encoding: "buffer",
            killSignal: "SIGKILL",
            maxBuffer: clipboardReadLimit,
            timeout: commandTimeout,
          });
          assert.deepEqual(stdout, expectedExport);
          console.log("Linux native Copy: exact X11 clipboard bytes verified.");
        },
        async exportCopy() {
          await chooseGtkExportDestination(exportDestination);
          await waitFor("the exported bank file", async () => {
            try {
              return (await readFile(exportDestination)).equals(expectedExport);
            } catch (error) {
              if (error.code === "ENOENT") return false;
              throw error;
            }
          });
          await assertInputsUnchanged();
        },
        saveCopy: () => saveGtkDirtyOpenAs(saveDestination),
      });
      assert.deepEqual(await readFile(exportDestination), expectedExport);
      assert.deepEqual(await readFile(saveDestination), bank("2345"));
    },
    { configHome: sharedConfig.path },
  );
  console.log(
    "Linux native editing, Copy XML, GTK export, navigation Cancel/Discard/Save As, and window close Cancel/Discard passed.",
  );

  const draft = "Draft Close.SC2Bank";
  await withNativeSession(
    application,
    "unapplied draft close",
    [[draft, bank("009")]],
    (command, context) =>
      verifyDraftClose(command, { ...context, name: draft, closeSender }),
  );
  console.log(
    "Linux native unapplied Table draft close Cancel and Discard passed.",
  );

  const save = "Save Close.SC2Bank";
  await withNativeSession(
    application,
    "Save As on close",
    [[save, bank("010")]],
    (command, context) =>
      verifySaveAsOnClose(command, { ...context, name: save, closeSender }),
    { configHome: sharedConfig.path },
  );
  console.log(
    "Linux native auto re-sign preference persisted across restart, and Save As chooser Cancel and verified Save before close passed.",
  );

  const unicodeBank = "Unicode Clipboard.SC2Bank";
  const openingXml =
    '\uFEFF<Bank version="1">\r\n<!-- Clipboard: \u00A0\u{1F600} e\u0301 -->\r\n' +
    '<Section name="Player"><Key name="Gold"><Value int="001"/></Key></Section>\r\n</Bank>';
  const preparedXml = openingXml.replace('int="001"', 'int="1234"');
  await withNativeSession(
    application,
    "Unicode clipboard text from UTF-16LE",
    [[unicodeBank, Buffer.from(openingXml, "utf16le")]],
    async (command, { assertInputsUnchanged }) => {
      await verifyClipboardXml({
        command,
        waitFor,
        controls: editorControls(command),
        name: unicodeBank,
        expectedXml: preparedXml,
        assertInputsUnchanged,
        async assertClipboard(expectedXml) {
          const expected = Buffer.from(expectedXml, "utf8");
          const targets = [
            { name: "UTF8_STRING", args: [] },
            { name: "text/plain;charset=utf-8", args: ["--plain-utf8"] },
          ];
          for (const { name, args } of targets) {
            const { stdout } = await execFileAsync(clipboardReader, args, {
              encoding: "buffer",
              killSignal: "SIGKILL",
              maxBuffer: clipboardReadLimit,
              timeout: commandTimeout,
            });
            assert.deepEqual(stdout, expected, `Clipboard target ${name}`);
            console.log(
              `Linux native Copy: exact ${name} Unicode text verified.`,
            );
          }
        },
      });
      await requestGtkWindowClose(closeSender);
      await discardGtkDirtyClose();
      await assertInputsUnchanged();
    },
  );
  console.log(
    "Linux native Copy: exact BOM, CRLF and Unicode X11 text from edited UTF-16LE passed.",
  );

  const currentBank = "Current.SC2Bank";
  const foreignName = "Foreign.SC2Bank";
  const signedName = "Foreign signed.sc2bank";
  // Independent fixed vector recorded in MACOS_EXTERNAL_SIGNING.md.
  const foreignXml =
    '<Bank version="1">\r\n<Section name="Wallet"><Key name="Credits"><Value int="000123"/></Key></Section>\r\n</Bank>';
  const foreignBytes = Buffer.from(foreignXml, "utf8");
  const foreignSignature = "89FC4F469AFCE71ADBFA9232810AB818EAF35D74";
  const signedBytes = Buffer.from(
    foreignXml.replace(
      "</Bank>",
      `<Signature value="${foreignSignature}"/></Bank>`,
    ),
    "utf8",
  );
  const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
  assert.equal(
    sha256(foreignBytes),
    "6d440abe3637eeefee843391ad4a7c3721c4632a6124d0f99e44b8a414a36086",
  );
  assert.equal(
    sha256(signedBytes),
    "8d30fd0e25e887c5ef73325df14759da460c2bb5173a08e853ba23e527ed73f9",
  );
  await withNativeSession(
    application,
    "external signed copy",
    [[currentBank, bank("001")]],
    async (command, { scratch, assertInputsUnchanged }) => {
      const foreignPath = join(scratch, foreignName);
      const signedPath = join(scratch, signedName);
      await writeFile(foreignPath, foreignBytes, { flag: "wx" });
      const assertFilesUnchanged = async () => {
        await assertInputsUnchanged();
        assert.deepEqual(await readFile(foreignPath), foreignBytes);
      };
      const assertSignedOutput = async () => {
        assert.deepEqual(await readFile(signedPath), signedBytes);
      };
      await verifyExternalSigning({
        command,
        waitFor,
        controls: editorControls(command),
        activeName: currentBank,
        foreignName,
        chooseSource: () =>
          chooseGtkExternalSigningSource(foreignPath, async (text) => {
            await assertGtkLocation("--gtk-open-location", text);
            console.log(
              "Linux native external source: focused Location text verified through AT-SPI.",
            );
          }),
        waitForSourceChooserReleased: waitForGtkExternalSourceChooserReleased,
        chooseDestination: () => chooseGtkSignedCopyDestination(signedPath),
        waitForDestinationChooserReleased: waitForGtkSignedCopyChooserReleased,
        assertFilesUnchanged,
        assertNoOutput: () =>
          assert.rejects(lstat(signedPath), { code: "ENOENT" }),
        assertSignedOutput,
      });
      await requestGtkWindowClose(closeSender);
      await discardGtkDirtyClose();
      await assertFilesUnchanged();
      await assertSignedOutput();
    },
  );
  const collectionName = "Imported collection";
  const collectionBankNames = [
    "CollectionOne.SC2Bank",
    "CollectionTwo.sC2bAnK",
  ];
  const refreshBankName = "After refresh.SC2Bank";
  const collectionInputs = [
    [collectionBankNames[0], bank("002")],
    [join("Nested", collectionBankNames[1]), bank("003")],
    ["Ignored.sc2bank.bak", bank("999")],
    ["Notes.txt", Buffer.from("Synthetic collection notes.\n", "utf8")],
  ];
  const refreshBankBytes = bank("004");
  await using manualFixture = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-collection-"),
  );
  const collectionPath = join(manualFixture.path, collectionName);
  const configHome = join(manualFixture.path, "config");
  await mkdir(join(collectionPath, "Nested"), { recursive: true });
  // Distinct child names prevent GTK inline completion into a sole child.
  await mkdir(join(collectionPath, "Empty sibling"));
  for (const [name, bytes] of collectionInputs)
    await writeFile(join(collectionPath, name), bytes, { flag: "wx" });
  const refreshBankPath = join(collectionPath, refreshBankName);
  let refreshBankCreated = false;
  const assertCollectionAt = async (directory) => {
    for (const [name, bytes] of collectionInputs)
      assert.deepEqual(await readFile(join(directory, name)), bytes);
    if (refreshBankCreated)
      assert.deepEqual(
        await readFile(join(directory, refreshBankName)),
        refreshBankBytes,
      );
    else
      await assert.rejects(lstat(join(directory, refreshBankName)), {
        code: "ENOENT",
      });
  };
  const assertCollectionUnchanged = () => assertCollectionAt(collectionPath);
  await withNativeSession(
    application,
    "manual bank collection",
    [[currentBank, bank("001")]],
    async (command, { assertInputsUnchanged }) => {
      const assertFilesUnchanged = async () => {
        await assertInputsUnchanged();
        await assertCollectionUnchanged();
      };
      await verifyManualRootSelection({
        command,
        waitFor,
        controls: editorControls(command),
        currentName: currentBank,
        collectionName,
        collectionPath,
        bankNames: collectionBankNames,
        refreshBankName,
        addRefreshBank: async () => {
          await writeFile(refreshBankPath, refreshBankBytes, { flag: "wx" });
          refreshBankCreated = true;
        },
        cancelChooser: cancelGtkManualFolderSelection,
        chooseCollection: () =>
          chooseGtkManualCollectionDirectory(collectionPath, (text) =>
            assertGtkLocation("--gtk-folder-location", text),
          ),
        waitForChooserReleased: waitForGtkManualFolderChooserReleased,
        assertFilesUnchanged,
      });
      assert(
        refreshBankCreated,
        "The fixture must exercise an actual refresh.",
      );
      await requestGtkWindowClose(closeSender);
      await discardGtkDirtyClose();
      await assertFilesUnchanged();
    },
    { configHome },
  );
  await withNativeSession(
    application,
    "restored manual collection",
    [],
    async (command) => {
      await verifyRestoredManualCollection({
        command,
        waitFor,
        controls: editorControls(command),
        collectionName,
        collectionPath,
        bankNames: [...collectionBankNames, refreshBankName],
        openBankName: collectionBankNames[0],
        openingValue: "002",
        assertFilesUnchanged: assertCollectionUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertCollectionUnchanged();
    },
    { configHome },
  );
  const recoveredCollectionName = "Recovered collection";
  const recoveredCollectionPath = join(
    manualFixture.path,
    recoveredCollectionName,
  );
  await assertCollectionUnchanged();
  await rename(collectionPath, recoveredCollectionPath);
  const assertRecoveredCollectionUnchanged = async () => {
    await assert.rejects(lstat(collectionPath), { code: "ENOENT" });
    await assertCollectionAt(recoveredCollectionPath);
  };
  await assertRecoveredCollectionUnchanged();
  await withNativeSession(
    application,
    "missing manual collection recovery",
    [],
    async (command) => {
      await verifyMissingManualCollectionRecovery({
        command,
        waitFor,
        controls: editorControls(command),
        missingCollectionName: collectionName,
        collectionName: recoveredCollectionName,
        collectionPath: recoveredCollectionPath,
        bankNames: [...collectionBankNames, refreshBankName],
        chooseCollection: () =>
          chooseGtkManualCollectionDirectory(recoveredCollectionPath, (text) =>
            assertGtkLocation("--gtk-folder-location", text),
          ),
        waitForChooserReleased: waitForGtkManualFolderChooserReleased,
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
      });
      await verifyAutomaticInventoryMode({
        command,
        waitFor,
        controls: editorControls(command),
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
        selectAutomatic: true,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertRecoveredCollectionUnchanged();
    },
    { configHome },
  );
  await withNativeSession(
    application,
    "automatic inventory mode after restart",
    [],
    async (command) => {
      await verifyAutomaticInventoryMode({
        command,
        waitFor,
        controls: editorControls(command),
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
        selectAutomatic: false,
      });
      await verifyAppearancePreferences({
        command,
        waitFor,
        controls: editorControls(command),
        selectAppearance: true,
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertRecoveredCollectionUnchanged();
    },
    { configHome },
  );
  await withNativeSession(
    application,
    "appearance preferences after restart",
    [],
    async (command) => {
      await verifyAppearancePreferences({
        command,
        waitFor,
        controls: editorControls(command),
        selectAppearance: false,
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await verifyAutomaticInventoryMode({
        command,
        waitFor,
        controls: editorControls(command),
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
        selectAutomatic: false,
      });
      await verifySidebarLayout({
        command,
        waitFor,
        controls: editorControls(command),
        resize: true,
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertRecoveredCollectionUnchanged();
    },
    { configHome },
  );
  await withNativeSession(
    application,
    "sidebar layout after restart",
    [],
    async (command) => {
      await verifySidebarLayout({
        command,
        waitFor,
        controls: editorControls(command),
        resize: false,
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await verifyAutomaticInventoryMode({
        command,
        waitFor,
        controls: editorControls(command),
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
        selectAutomatic: false,
      });
      await verifySidebarPointerLayout({
        command,
        waitFor,
        controls: editorControls(command),
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertRecoveredCollectionUnchanged();
    },
    { configHome },
  );
  await withNativeSession(
    application,
    "pointer sidebar layout after restart",
    [],
    async (command) => {
      await verifySidebarLayout({
        command,
        waitFor,
        controls: editorControls(command),
        resize: false,
        expectedWidth: 40,
        assertUnchanged: assertRecoveredCollectionUnchanged,
      });
      await verifyAutomaticInventoryMode({
        command,
        waitFor,
        controls: editorControls(command),
        assertFilesUnchanged: assertRecoveredCollectionUnchanged,
        selectAutomatic: false,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertRecoveredCollectionUnchanged();
    },
    { configHome },
  );
  await using darkConfig = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-dark-preference-"),
  );
  const gtkSettingsDirectory = join(darkConfig.path, "gtk-3.0");
  const gtkSettingsPath = join(gtkSettingsDirectory, "settings.ini");
  const gtkSettingsBytes = Buffer.from(
    "[Settings]\ngtk-application-prefer-dark-theme=true\n",
    "utf8",
  );
  await mkdir(gtkSettingsDirectory);
  await writeFile(gtkSettingsPath, gtkSettingsBytes, { flag: "wx" });
  const assertDarkProfileUnchanged = async () => {
    assert.deepEqual(await readFile(gtkSettingsPath), gtkSettingsBytes);
    await assertRecoveredCollectionUnchanged();
  };
  await withNativeSession(
    application,
    "System appearance with an isolated GTK dark preference",
    [],
    async (command) => {
      await verifySystemDarkPreference({
        command,
        waitFor,
        controls: editorControls(command),
        assertUnchanged: assertDarkProfileUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertDarkProfileUnchanged();
    },
    { configHome: darkConfig.path },
  );
  await using accountFixture = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-account-scopes-"),
  );
  const accountCollectionName = "Scoped collection";
  const accountCollectionPath = join(
    accountFixture.path,
    accountCollectionName,
  );
  const accountScopes = [
    {
      label: "1-S2-1-101",
      bankName: "Shared.SC2Bank",
      metadata: ["1-S2-1-101 · 1-S2-1-201"],
    },
    {
      label: "2-S2-1-102",
      bankName: "Shared.SC2Bank",
      metadata: ["2-S2-1-102 · 2-S2-1-202"],
    },
    { label: "Account", bankName: "Legacy.SC2Bank", metadata: [] },
  ];
  const accountInputs = [
    [
      "Accounts/11/1-S2-1-101/Banks/1-S2-1-201/.hidden/Nested/Shared.SC2Bank",
      bank("011"),
    ],
    ["Accounts/22/2-S2-1-102/Banks/2-S2-1-202/Shared.SC2Bank", bank("022")],
    ["Accounts/33/Banks/Legacy.SC2Bank", bank("033")],
    ["Accounts/11/1-S2-1-101/Banks/1-S2-1-201/Shared.SC2Bank.bak", bank("999")],
    ["Notes.txt", Buffer.from("Synthetic scoped collection.\n", "utf8")],
  ];
  await mkdir(join(accountCollectionPath, "Empty sibling"), {
    recursive: true,
  });
  for (const [name, bytes] of accountInputs) {
    const destination = join(accountCollectionPath, name);
    await mkdir(dirname(destination), { recursive: true });
    await writeFile(destination, bytes, { flag: "wx" });
  }
  const accountRefreshBank = {
    ...accountScopes[0],
    bankName: "After refresh.SC2Bank",
  };
  const accountRefreshPath = join(
    accountCollectionPath,
    "Accounts/11/1-S2-1-101/Banks/1-S2-1-201",
    accountRefreshBank.bankName,
  );
  const accountRefreshBytes = bank("044");
  let accountRefreshCreated = false;
  const assertAccountInputsUnchanged = async () => {
    for (const [name, bytes] of accountInputs)
      assert.deepEqual(
        await readFile(join(accountCollectionPath, name)),
        bytes,
      );
    if (accountRefreshCreated)
      assert.deepEqual(await readFile(accountRefreshPath), accountRefreshBytes);
    else await assert.rejects(lstat(accountRefreshPath), { code: "ENOENT" });
    await assertRecoveredCollectionUnchanged();
  };
  await withNativeSession(
    application,
    "native account-scoped inventory",
    [],
    async (command) => {
      await verifyAccountScopes({
        command,
        waitFor,
        controls: editorControls(command),
        collectionName: accountCollectionName,
        collectionPath: accountCollectionPath,
        scopes: accountScopes,
        refreshBank: accountRefreshBank,
        addRefreshBank: async () => {
          await writeFile(accountRefreshPath, accountRefreshBytes, {
            flag: "wx",
          });
          accountRefreshCreated = true;
        },
        chooseCollection: () =>
          chooseGtkManualCollectionDirectory(accountCollectionPath, (text) =>
            assertGtkLocation("--gtk-folder-location", text),
          ),
        waitForChooserReleased: waitForGtkManualFolderChooserReleased,
        assertFilesUnchanged: assertAccountInputsUnchanged,
      });
      assert(
        accountRefreshCreated,
        "The account fixture must exercise an actual Refresh.",
      );
      await requestGtkWindowClose(closeSender);
      await waitForWindowGone("StarBank Reloaded");
      await assertAccountInputsUnchanged();
    },
  );
  const failedOpenCurrent = "Current.SC2Bank";
  const failedOpenBroken = "Broken.SC2Bank";
  const failedOpenLast = "Last.SC2Bank";
  await withNativeSession(
    application,
    "malformed queued bank after native Discard",
    [
      [failedOpenCurrent, bank("001")],
      [failedOpenBroken, Buffer.from("<Bank><", "utf8")],
      [failedOpenLast, bank("099")],
    ],
    async (command, { assertInputsUnchanged }) => {
      await verifyQueuedOpenFailure({
        command,
        waitFor,
        controls: editorControls(command),
        currentName: failedOpenCurrent,
        brokenName: failedOpenBroken,
        lastName: failedOpenLast,
        discardOpen: discardGtkDirtyOpen,
        assertInputsUnchanged,
      });
      await requestGtkWindowClose(closeSender);
      await discardGtkDirtyClose();
      await assertInputsUnchanged();
    },
  );
  await using backupPreferenceFixture = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-backup-preferences-"),
  );
  const backupConfigHome = join(backupPreferenceFixture.path, "config");
  const managedBackupPath = join(
    backupPreferenceFixture.path,
    "Managed backups",
  );
  await mkdir(managedBackupPath);
  const managedBackupIdentity = await lstat(managedBackupPath, {
    bigint: true,
  });
  // Both native stores use app_config_dir: the private XDG config home plus identifier.
  const bundleConfigs = await Promise.all(
    ["tauri.conf.json", "tauri.linux.conf.json"].map(async (name) =>
      JSON.parse(
        await readFile(
          new URL(`../src-tauri/${name}`, import.meta.url),
          "utf8",
        ),
      ),
    ),
  );
  const identifier = bundleConfigs[0].identifier;
  assert.match(identifier, /^[A-Za-z0-9][A-Za-z0-9.-]+$/);
  for (const config of bundleConfigs) {
    assert(config.identifier === undefined || config.identifier === identifier);
    for (const key of ["appDirectoriesOverride", "app-directories-override"])
      assert(
        !Object.hasOwn(config.app ?? {}, key),
        "App directory overrides require an updated private fixture.",
      );
  }
  const backupAppConfig = join(backupConfigHome, identifier);
  const backupPreferencesPath = join(
    backupAppConfig,
    "backup-preferences.json",
  );
  const backupSettingsPath = join(backupAppConfig, "settings.json");
  const assertBackupInputsUnchanged = async () => {
    await assertAccountInputsUnchanged();
    const current = await lstat(managedBackupPath, { bigint: true });
    assert(current.isDirectory() && !current.isSymbolicLink());
    assert.equal(current.dev, managedBackupIdentity.dev);
    assert.equal(current.ino, managedBackupIdentity.ino);
    assert.deepEqual(await readdir(managedBackupPath), []);
  };
  const backupWelcome = async (controls) =>
    (await controls.content(".editor-welcome h1")) === "StarBank Reloaded" &&
    (await controls.content('.editor-welcome p[role="status"]')) ===
      "No bank open." &&
    (await controls.content(".document-editor")) === null &&
    (await controls.content(queue)) === null;
  const closeBackupSettings = async (controls) => {
    await controls.clickButton("Back to editor");
    await waitFor("the unopened backup-preferences welcome view", () =>
      backupWelcome(controls),
    );
    await requestGtkWindowClose(closeSender);
    await waitForWindowGone("StarBank Reloaded");
    await assertBackupInputsUnchanged();
  };
  let backupPreferenceReceipt;
  await withNativeSession(
    application,
    "managed backup folder and retention preferences",
    [],
    async (command) => {
      const controls = editorControls(command);
      await waitFor("the fresh backup-preferences welcome view", () =>
        backupWelcome(controls),
      );
      backupPreferenceReceipt = await verifyBackupPreferencesSelection({
        command,
        waitFor,
        controls,
        managedPath: managedBackupPath,
        backupPreferencesPath,
        settingsPath: backupSettingsPath,
        cancelChooser: cancelGtkManagedBackupFolderSelection,
        chooseDirectory: () =>
          chooseGtkManagedBackupDirectory(managedBackupPath, (text) =>
            assertGtkLocation("--gtk-backup-folder-location", text),
          ),
        waitForChooserReleased: waitForGtkManagedBackupChooserReleased,
        assertFilesUnchanged: assertBackupInputsUnchanged,
      });
      await closeBackupSettings(controls);
    },
    { configHome: backupConfigHome },
  );
  assert(
    backupPreferenceReceipt,
    "The first session must return persisted preference evidence.",
  );
  await withNativeSession(
    application,
    "managed backup preferences after restart",
    [],
    async (command) => {
      const controls = editorControls(command);
      await waitFor("the restarted backup-preferences welcome view", () =>
        backupWelcome(controls),
      );
      await verifyBackupPreferencesRestart({
        command,
        waitFor,
        controls,
        managedPath: managedBackupPath,
        backupPreferencesPath,
        settingsPath: backupSettingsPath,
        receipt: backupPreferenceReceipt,
        assertFilesUnchanged: assertBackupInputsUnchanged,
      });
      await closeBackupSettings(controls);
    },
    { configHome: backupConfigHome },
  );
  await using backupCopyDirectory = await mkdtempDisposable(
    join(tmpdir(), "starbank-linux-backup-copy-"),
  );
  const backupCopyFixture = await prepareBackupCopyFixture(
    cli,
    backupCopyDirectory.path,
  );
  await withNativeSession(
    application,
    "verified backup-copy chooser Cancel and Accept",
    [],
    async (command) => {
      await verifyInstalledBackupCopy({
        controls: editorControls(command),
        waitFor,
        fixture: backupCopyFixture,
        cancelChooser: cancelGtkBackupCopy,
        chooseDestination: () =>
          chooseGtkBackupCopyDestination(backupCopyFixture.output, (text) =>
            assertGtkLocation("--gtk-backup-copy-location", text),
          ),
        waitForChooserReleased: waitForGtkBackupCopyChooserReleased,
      });
      await requestGtkWindowClose(closeSender);
      await discardGtkDirtyClose();
      await waitForWindowGone("StarBank Reloaded");
      await backupCopyFixture.assertUnchanged(true);
    },
    { applicationArgumentsPrefix: [backupCopyFixture.source] },
  );
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  assert.equal(
    process.platform,
    "linux",
    "Run the native WebView check on Linux under Xvfb.",
  );
  assert(process.env.DISPLAY, "Start the check with xvfb-run.");
  assert.equal(
    process.argv.length,
    7,
    "Pass the packaged application, X11 close sender, clipboard reader, AT-SPI probe and CLI paths.",
  );
  await run(
    resolve(process.argv[2]),
    resolve(process.argv[3]),
    resolve(process.argv[4]),
    resolve(process.argv[5]),
    resolve(process.argv[6]),
  );
}
