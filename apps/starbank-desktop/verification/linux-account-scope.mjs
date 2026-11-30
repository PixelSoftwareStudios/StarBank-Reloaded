import assert from "node:assert/strict";
import { basename, isAbsolute } from "node:path";

const settings = 'section[aria-label="Settings"]';
const sidebar = "aside.map-pane";
const elementKey = "element-6066-11e4-a52e-4f735466cecf";
const allAccounts = "All accounts";

/** Exercises actual native discovery scopes without opening or modifying a bank. */
export async function verifyAccountScopes({
  command,
  waitFor,
  controls,
  collectionName,
  collectionPath,
  scopes,
  refreshBank,
  addRefreshBank,
  chooseCollection,
  waitForChooserReleased,
  assertFilesUnchanged,
}) {
  assert(isAbsolute(collectionPath));
  assert.equal(basename(collectionPath), collectionName);
  assert.equal(scopes.length, 3);
  assert.equal(new Set(scopes.map((scope) => scope.label)).size, 3);
  assert.equal(refreshBank.label, scopes[0].label);
  assert(!scopes.some((scope) => scope.bankName === refreshBank.bankName));
  assert.equal(typeof addRefreshBank, "function");
  let inventoryRows = [...scopes];
  const { click, clickButton, content, hasHistory } = controls;
  const evaluate = (script, ...args) =>
    command("/execute/sync", "POST", { script, args });
  const stage = (message) =>
    console.log(`Linux native account scope: ${message}`);
  const read = () =>
    evaluate(
      `const panes = document.querySelectorAll(arguments[0]);
      if (panes.length !== 1) return null;
      const pane = panes[0];
      const panels = document.querySelectorAll(arguments[1]);
      if (panels.length > 1) return null;
      const settingGroups = panels.length === 1 ? Array.from(panels[0].querySelectorAll("fieldset"))
        .filter((group) => group.querySelector(":scope > legend")?.textContent.trim() === "Bank discovery") : [];
      if (panels.length === 1 && settingGroups.length !== 1) return null;
      function selectIn(root, label) {
        const fields = Array.from(root.querySelectorAll("select"))
          .filter((field) => field.labels?.[0]?.querySelector(":scope > span")?.textContent.trim() === label);
        if (fields.length !== 1 || fields[0].matches(":disabled") || fields[0].getClientRects().length === 0) return null;
        const field = fields[0];
        return { value: field.value, options: Array.from(field.options, (option) => ({
          value: option.value, label: option.text, disabled: option.disabled,
        })) };
      }
      return {
        sidebar: selectIn(pane, "Bank account or player"),
        settings: settingGroups.length === 1 ? selectIn(settingGroups[0], "Account") : null,
        settingRoots: settingGroups.length === 1 ? Array.from(settingGroups[0].querySelectorAll("p[title]"), (node) => node.title) : [],
        settingStatuses: settingGroups.length === 1 ? Array.from(settingGroups[0].querySelectorAll('[role="status"]'), (node) => node.textContent.trim()) : [],
        roots: Array.from(pane.querySelectorAll("header p[title]"), (node) => node.title),
        banks: Array.from(pane.querySelectorAll('ul[aria-label="Bank files"] li > button'), (button) => ({
          name: button.firstElementChild?.tagName === "SPAN" ? button.firstElementChild.textContent.trim() : null,
          metadata: Array.from(button.querySelectorAll("span[title]"), (node) => node.title),
          unmatched: Array.from(button.children).filter((node) => node.textContent.trim() === "Unmatched map").length,
          current: button.getAttribute("aria-current"), disabled: button.matches(":disabled"),
        })),
        bankLists: pane.querySelectorAll('ul[aria-label="Bank files"]').length,
        maps: pane.querySelectorAll('ul[aria-label="Maps"]').length,
        statuses: Array.from(pane.querySelectorAll('[role="status"]'), (node) => node.textContent.trim()),
        scanning: pane.querySelector("progress") !== null,
        documents: document.querySelectorAll(".document-editor").length,
        queues: document.querySelectorAll('aside[aria-label="File open requests"]').length,
        dirty: document.querySelectorAll(".editor-dirty-status, .editor-draft-actions").length,
        alerts: document.querySelectorAll('[role="alert"]').length,
      };`,
      sidebar,
      settings,
    );
  let choices;
  function pickerMatches(picker, selected) {
    return (
      picker?.value === selected &&
      JSON.stringify(picker.options) === JSON.stringify(choices)
    );
  }
  function matches(state, selected, expected, inSettings = false) {
    const expectedRows = expected
      .map(({ bankName, metadata }) => JSON.stringify([bankName, metadata]))
      .sort();
    return (
      state?.roots.length === 1 &&
      state.roots[0] === collectionName &&
      state.bankLists === 1 &&
      state.maps === 0 &&
      state.statuses.length === 1 &&
      state.statuses[0] === "No cached maps found." &&
      !state.scanning &&
      state.documents === 0 &&
      state.queues === 0 &&
      state.dirty === 0 &&
      state.alerts === 0 &&
      pickerMatches(state.sidebar, selected) &&
      (!inSettings ||
        (pickerMatches(state.settings, selected) &&
          JSON.stringify(state.settingRoots) ===
            JSON.stringify([collectionName]) &&
          JSON.stringify(state.settingStatuses) ===
            JSON.stringify(["Bank inventory ready."]))) &&
      state.banks.length === expected.length &&
      state.banks.every(
        (bank) =>
          !bank.disabled && bank.current === null && bank.unmatched === 1,
      ) &&
      JSON.stringify(
        state.banks
          .map((bank) => JSON.stringify([bank.name, bank.metadata]))
          .sort(),
      ) === JSON.stringify(expectedRows)
    );
  }
  async function choose(label, inSettings = false) {
    const expected = choices.find((choice) => choice.label === label);
    assert(expected);
    const option = await evaluate(
      `const root = document.querySelector(arguments[0]);
      if (!root) return null;
      const fields = Array.from(root.querySelectorAll("select"))
        .filter((field) => field.labels?.[0]?.querySelector(":scope > span")?.textContent.trim() === arguments[1]);
      if (fields.length !== 1 || fields[0].matches(":disabled") || fields[0].getClientRects().length === 0) return null;
      const options = Array.from(fields[0].options)
        .filter((option) => option.value === arguments[2] && option.text === arguments[3] && !option.disabled);
      return options.length === 1 ? options[0] : null;`,
      inSettings ? settings : sidebar,
      inSettings ? "Account" : "Bank account or player",
      expected.value,
      label,
    );
    assert.equal(typeof option?.[elementKey], "string");
    await command(`/element/${option[elementKey]}/click`, "POST", {});
    const rows =
      label === allAccounts
        ? inventoryRows
        : inventoryRows.filter((scope) => scope.label === label);
    await waitFor(`the exact ${label} account inventory`, async () =>
      matches(await read(), expected.value, rows, inSettings),
    );
    await assertFilesUnchanged();
    return expected.value;
  }
  const welcome = async () =>
    (await content(".editor-welcome h1")) === "StarBank Reloaded" &&
    (await content('.editor-welcome p[role="status"]')) === "No bank open." &&
    (await content(settings)) === null &&
    !(await hasHistory());

  await waitFor("the fresh unopened account fixture", welcome);
  const location = new URL(await command("/url"));
  assert.equal(location.protocol, "tauri:");
  assert.equal(location.host, "localhost");
  await assertFilesUnchanged();
  await click('button[aria-label="Settings"]', null);
  await click(`${settings} button`, "Select Folder…");
  await chooseCollection();
  await waitForChooserReleased();
  const initial = await waitFor(
    "three native account choices and all distinct rows",
    async () => {
      const state = await read();
      const options = state?.sidebar?.options;
      if (
        options?.length !== 4 ||
        options[0].value !== "" ||
        options[0].label !== allAccounts ||
        options.some((option) => option.disabled) ||
        new Set(options.map((option) => option.value)).size !== 4 ||
        JSON.stringify(
          options
            .slice(1)
            .map((option) => option.label)
            .sort(),
        ) !== JSON.stringify(scopes.map((scope) => scope.label).sort())
      )
        return null;
      choices = options;
      return matches(state, "", scopes, true) ? state : null;
    },
  );
  choices = initial.sidebar.options;
  await assertFilesUnchanged();
  await clickButton("Back to editor");
  await waitFor(
    "All accounts without an opened bank",
    async () => (await welcome()) && matches(await read(), "", scopes),
  );
  for (const scope of scopes) await choose(scope.label);
  await click('button[aria-label="Settings"]', null);
  const legacy = choices.find(
    (choice) => choice.label === scopes[2].label,
  ).value;
  await waitFor("Settings synchronized to the legacy account", async () =>
    matches(await read(), legacy, [scopes[2]], true),
  );
  const selected = await choose(scopes[0].label, true);
  await clickButton("Back to editor");
  await waitFor(
    "sidebar synchronized from Settings",
    async () =>
      (await welcome()) && matches(await read(), selected, [scopes[0]]),
  );
  await choose(allAccounts);
  await choose(scopes[0].label);
  await addRefreshBank();
  assert(
    matches(await read(), selected, [scopes[0]]),
    "New bank must remain undiscovered until explicit Refresh.",
  );
  inventoryRows = [...scopes, refreshBank];
  await click(`${sidebar} header button`, "Refresh");
  await waitFor(
    "Refresh retaining the selected account",
    async () =>
      (await welcome()) &&
      matches(await read(), selected, [scopes[0], refreshBank]),
  );
  await assertFilesUnchanged();
  await choose(allAccounts);
  await waitFor("the restored all-account welcome view", welcome);
  stage(
    "Native same-name/hidden/legacy scopes filtered, synchronized and refreshed without opening a bank.",
  );
}
