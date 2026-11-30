import assert from "node:assert/strict";
import { lstat, readdir, readFile } from "node:fs/promises";
import { basename, isAbsolute } from "node:path";

const settings = 'section[aria-label="Settings"]';
const settingsCheckbox = `${settings} input[type="checkbox"]`;
const retentionLabel = "Newest managed backups per bank";
const ordinaryLabel = "Wrap Raw View lines";
const elementKey = "element-6066-11e4-a52e-4f735466cecf";
const preferencesName = "backup-preferences.json";
const settingsName = "settings.json";
const maximumRecordBytes = 64 * 1024;
const keepNewest = 3;

function stage(message) {
  console.log(`Linux native backup preferences: ${message}`);
}

function requireFixturePaths({
  managedPath,
  backupPreferencesPath,
  settingsPath,
}) {
  for (const path of [managedPath, backupPreferencesPath, settingsPath]) {
    assert.equal(typeof path, "string");
    assert(isAbsolute(path), "Backup settings fixture paths must be absolute.");
    assert(
      !/\p{Cc}/u.test(path),
      "Fixture paths cannot contain control characters.",
    );
  }
  assert.equal(basename(backupPreferencesPath), preferencesName);
  assert.equal(basename(settingsPath), settingsName);
  assert.notEqual(managedPath, backupPreferencesPath);
  assert.notEqual(managedPath, settingsPath);
  assert.notEqual(backupPreferencesPath, settingsPath);
}

async function record(path) {
  let info;
  try {
    info = await lstat(path);
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
  assert(
    info.isFile() && !info.isSymbolicLink(),
    "Expected a regular native preference record.",
  );
  assert(
    info.size <= maximumRecordBytes,
    "Native preference record exceeded its bound.",
  );
  const bytes = await readFile(path);
  assert(bytes.length <= maximumRecordBytes);
  const text = bytes.toString("utf8");
  assert.deepEqual(
    Buffer.from(text),
    bytes,
    "Native preference record must be UTF-8.",
  );
  return { bytes, text, value: JSON.parse(text) };
}

async function emptyManagedFolder(path, expected) {
  const info = await lstat(path, { bigint: true });
  assert(
    info.isDirectory() && !info.isSymbolicLink(),
    "Expected the owned managed fixture folder.",
  );
  const identity = { device: info.dev, inode: info.ino };
  if (expected)
    assert.deepEqual(identity, expected, "The managed fixture folder changed.");
  assert.deepEqual(
    await readdir(path),
    [],
    "Settings must not create or remove backup payloads.",
  );
  return identity;
}

function readers(command) {
  const evaluate = (script, ...args) =>
    command("/execute/sync", "POST", { script, args });
  const read = () =>
    evaluate(
      `const panels = document.querySelectorAll(arguments[0]);
      if (panels.length !== 1) return null;
      const groups = Array.from(panels[0].querySelectorAll("fieldset"))
        .filter((group) => group.querySelector(":scope > legend")?.textContent.trim() === "Saving");
      if (groups.length !== 1 || groups[0].matches(":disabled") || groups[0].querySelector('[role="alert"]')) return null;
      const group = groups[0];
      const locations = Array.from(group.querySelectorAll("span"))
        .filter((node) => node.textContent.trim() === "Managed backup folder");
      if (locations.length !== 1) return null;
      const name = locations[0].parentElement?.querySelector("strong");
      const inputs = Array.from(group.querySelectorAll('input[type="text"]'))
        .filter((field) => field.labels?.[0]?.textContent.trim() === arguments[1]);
      if (!name || inputs.length !== 1) return null;
      const field = inputs[0];
      if (field.matches(":disabled") || field.getClientRects().length === 0) return null;
      const buttons = Array.from(group.querySelectorAll("button"));
      function button(label) {
        const matches = buttons.filter((item) => item.textContent.trim() === label);
        if (matches.length !== 1 || matches[0].getClientRects().length === 0) return null;
        return { disabled: matches[0].matches(":disabled") };
      }
      const choose = button("Choose backup folder…");
      const save = button("Save retention");
      const reset = button("Use app default");
      const wraps = Array.from(panels[0].querySelectorAll('input[type="checkbox"]'))
        .filter((item) => item.labels?.[0]?.textContent.trim() === arguments[2]);
      if (!choose || !save || wraps.length !== 1 || wraps[0].matches(":disabled")) return null;
      return {
        name: name.textContent.trim(), retention: field.value,
        invalid: field.getAttribute("aria-invalid") === "true",
        choose, save, reset, wrapRaw: wraps[0].checked,
        statuses: Array.from(group.querySelectorAll('[role="status"]'), (node) => node.textContent.trim()),
      };`,
      settings,
      retentionLabel,
      ordinaryLabel,
    );
  return { read };
}

function matches(state, name, retention, reset) {
  return (
    state?.name === name &&
    state.retention === retention &&
    !state.invalid &&
    !state.choose.disabled &&
    state.save.disabled &&
    state.statuses.length === 0 &&
    (reset ? state.reset?.disabled === false : state.reset === null)
  );
}

async function openSettings(command, waitFor, controls) {
  const location = new URL(await command("/url"));
  assert.equal(location.protocol, "tauri:");
  assert.equal(location.host, "localhost");
  assert.equal(
    await controls.content(".editor-welcome h1"),
    "StarBank Reloaded",
  );
  assert.equal(await controls.content(".document-editor"), null);
  await controls.click('button[aria-label="Settings"]', null);
  const view = readers(command);
  await waitFor("the enabled native managed backup settings", view.read);
  return view;
}

function assertSelectedRecord(saved, managedPath, retention) {
  assert(saved, "The native operation must persist backup preferences.");
  assert.deepEqual(Object.keys(saved.value).sort(), [
    "folders",
    "keepNewest",
    "selected",
    "version",
  ]);
  assert.equal(saved.value.version, 1);
  assert.equal(saved.value.selected, 0);
  assert.equal(saved.value.keepNewest, retention);
  assert.equal(saved.value.folders.length, 1);
  const grant = saved.value.folders[0];
  assert(Array.isArray(grant.path));
  assert.deepEqual(
    grant.path,
    [...Buffer.from(managedPath)],
    "The grant records the actually chosen folder.",
  );
  assert(grant.identity && typeof grant.identity === "object");
}

/** First fresh process: cancel/select the actual managed-folder chooser and save preferences. */
export async function verifyBackupPreferencesSelection(options) {
  requireFixturePaths(options);
  const {
    command,
    waitFor,
    controls,
    managedPath,
    backupPreferencesPath,
    settingsPath,
    cancelChooser,
    chooseDirectory,
    waitForChooserReleased,
    assertFilesUnchanged,
  } = options;
  for (const callback of [
    cancelChooser,
    chooseDirectory,
    waitForChooserReleased,
    assertFilesUnchanged,
  ])
    assert.equal(typeof callback, "function");
  const managedIdentity = await emptyManagedFolder(managedPath);
  assert.equal(
    await record(backupPreferencesPath),
    null,
    "This case requires fresh private backup preferences.",
  );
  const view = await openSettings(command, waitFor, controls);
  await waitFor("default managed location and Keep all", async () =>
    matches(await view.read(), "App default", "", false),
  );

  stage("Canceling the actual managed backup folder chooser.");
  await controls.clickButton("Choose backup folder…");
  await cancelChooser();
  await waitFor("unchanged usable backup settings after Cancel", async () =>
    matches(await view.read(), "App default", "", false),
  );
  await waitForChooserReleased();
  assert.equal(
    await record(backupPreferencesPath),
    null,
    "Cancel cannot persist a backup choice.",
  );
  await assertFilesUnchanged();

  stage("Selecting the owned managed folder through its native chooser.");
  await controls.clickButton("Choose backup folder…");
  await chooseDirectory();
  await waitFor("the chosen managed folder in Settings", async () =>
    matches(await view.read(), basename(managedPath), "", true),
  );
  await waitForChooserReleased();
  const selected = await record(backupPreferencesPath);
  assertSelectedRecord(selected, managedPath, null);

  const field = await controls.findControl(
    `${settings} input[type="text"]`,
    retentionLabel,
  );
  assert.equal(
    typeof field?.[elementKey],
    "string",
    "Missing enabled retention input.",
  );
  await command(`/element/${field[elementKey]}/click`, "POST", {});
  await command(`/element/${field[elementKey]}/value`, "POST", {
    text: String(keepNewest),
  });
  await controls.clickButton("Save retention");
  await waitFor("the persisted retention count", async () =>
    matches(await view.read(), basename(managedPath), String(keepNewest), true),
  );
  const retained = await record(backupPreferencesPath);
  assertSelectedRecord(retained, managedPath, keepNewest);

  await waitFor("the initial ordinary Raw wrap preference", () =>
    controls.findControl(settingsCheckbox, ordinaryLabel, false),
  );
  await controls.click(settingsCheckbox, ordinaryLabel);
  const ordinary = await waitFor(
    "an actual persisted ordinary preference write",
    async () => {
      const saved = await record(settingsPath);
      return saved?.value.wrapRaw === true ? saved : null;
    },
  );
  await waitFor("the checked ordinary preference", () =>
    controls.findControl(settingsCheckbox, ordinaryLabel, true),
  );
  await waitFor(
    "backup controls retained after the ordinary preference write",
    async () =>
      matches(
        await view.read(),
        basename(managedPath),
        String(keepNewest),
        true,
      ),
  );
  assert.deepEqual(
    (await record(backupPreferencesPath)).bytes,
    retained.bytes,
    "Ordinary preference writes cannot reset the separate backup record.",
  );
  await emptyManagedFolder(managedPath, managedIdentity);
  await assertFilesUnchanged();
  stage(
    "Cancel, folder selection, retention 3 and independent preference persistence passed.",
  );
  return {
    backupPreferencesBytes: Buffer.from(retained.bytes),
    settingsBytes: Buffer.from(ordinary.bytes),
    managedIdentity,
  };
}

/** Fresh process with the same private configuration: observe restoration, then use app default. */
export async function verifyBackupPreferencesRestart(options) {
  requireFixturePaths(options);
  const {
    command,
    waitFor,
    controls,
    managedPath,
    backupPreferencesPath,
    settingsPath,
    receipt,
    assertFilesUnchanged,
  } = options;
  assert(Buffer.isBuffer(receipt.backupPreferencesBytes));
  assert(Buffer.isBuffer(receipt.settingsBytes));
  assert.equal(typeof assertFilesUnchanged, "function");
  await emptyManagedFolder(managedPath, receipt.managedIdentity);
  assert.deepEqual(
    (await record(backupPreferencesPath)).bytes,
    receipt.backupPreferencesBytes,
  );
  assert.deepEqual((await record(settingsPath)).bytes, receipt.settingsBytes);
  const view = await openSettings(command, waitFor, controls);
  await waitFor(
    "restored selected folder, retention and ordinary preference without re-saving",
    async () => {
      const state = await view.read();
      return (
        matches(state, basename(managedPath), String(keepNewest), true) &&
        state.wrapRaw
      );
    },
  );
  assert.deepEqual(
    (await record(backupPreferencesPath)).bytes,
    receipt.backupPreferencesBytes,
    "Reading restored settings cannot rewrite the backup record.",
  );
  assert.deepEqual((await record(settingsPath)).bytes, receipt.settingsBytes);
  await assertFilesUnchanged();
  stage("Selected managed folder and retention 3 restored in a fresh process.");

  await controls.clickButton("Use app default");
  await waitFor("app default with the same saved retention", async () =>
    matches(await view.read(), "App default", String(keepNewest), false),
  );
  const reset = await record(backupPreferencesPath);
  assert.equal(reset.value.selected, null);
  assert.equal(reset.value.keepNewest, keepNewest);
  const priorText = receipt.backupPreferencesBytes.toString("utf8");
  const selectedToken = '"selected":0';
  assert.equal(priorText.split(selectedToken).length, 2);
  assert.deepEqual(
    reset.bytes,
    Buffer.from(priorText.replace(selectedToken, '"selected":null')),
    "Using app default changes only selection and retains the exact folder authorization and retention record.",
  );
  assert.deepEqual((await record(settingsPath)).bytes, receipt.settingsBytes);
  await emptyManagedFolder(managedPath, receipt.managedIdentity);
  await assertFilesUnchanged();
  stage(
    "Use app default retained the count and exact earlier folder authorization.",
  );
}
