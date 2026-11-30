import assert from "node:assert/strict";

const queue = 'aside[aria-label="File open requests"]';
const gold = 'table input[aria-label="Gold value"]';
const dirtyStatus = "Unsaved changes in 1 section";
const selectedTab = 'button[role="tab"][aria-selected="true"]';

/** A rejected queued open must not discard the current document or its history. */
export async function verifyQueuedOpenFailure({
  command,
  waitFor,
  controls,
  currentName,
  brokenName,
  lastName,
  discardOpen,
  assertInputsUnchanged,
}) {
  assert.equal(new Set([currentName, brokenName, lastName]).size, 3);
  assert.equal(typeof discardOpen, "function");
  const {
    applyGold,
    click,
    clickButton,
    content,
    findControl,
    openInitialBank,
    queuedName,
    stageGold,
    tableValue,
  } = controls;
  const evaluate = (script, ...args) =>
    command("/execute/sync", "POST", { script, args });
  const stage = (message) =>
    console.log(`Linux native queued-open failure: ${message}`);
  const editor = () =>
    evaluate(
      `const [fieldSelector, queueSelector] = arguments;
      const field = document.querySelector(fieldSelector);
      const paths = document.querySelectorAll('[role="group"][aria-label="Bank file path"]');
      const views = document.querySelectorAll(".document-editor");
      function enabled(name) {
        const buttons = Array.from(views[0]?.querySelectorAll("button") ?? [])
          .filter((button) => button.textContent.trim() === name);
        return buttons.length === 1 && !buttons[0].matches(":disabled") &&
          buttons[0].getAttribute("aria-disabled") !== "true" &&
          !buttons[0].hasAttribute("data-disabled");
      }
      return {
        documents: views.length,
        breadcrumbs: paths.length === 1 ? Array.from(paths[0].querySelectorAll("li > bdi"), (node) => node.textContent) : null,
        editable: field?.readOnly === false && !field.matches(":disabled") && field.getClientRects().length > 0,
        tableDraft: field?.hasAttribute("data-table-draft") !== false,
        drafts: document.querySelectorAll(".editor-draft-actions").length,
        undo: enabled("Undo"), redo: enabled("Redo"),
        queuedTitles: Array.from(document.querySelectorAll(queueSelector + " p[title]"), (node) => node.title),
        queuedStatus: Array.from(document.querySelectorAll(queueSelector + ' p[role="status"]'), (node) => node.textContent.trim()),
      };`,
      gold,
      queue,
    );
  let breadcrumbs;
  async function retained(value, dirty, canUndo, canRedo) {
    const observed = await editor();
    return (
      (await content(".document-editor h1")) === currentName &&
      (await content(selectedTab)) === "Table View" &&
      (await tableValue()) === value &&
      (await content(".editor-dirty-status")) ===
        (dirty ? dirtyStatus : null) &&
      observed.documents === 1 &&
      observed.editable &&
      !observed.tableDraft &&
      observed.drafts === 0 &&
      observed.undo === canUndo &&
      observed.redo === canRedo &&
      JSON.stringify(observed.breadcrumbs) === JSON.stringify(breadcrumbs)
    );
  }
  async function lastOnly() {
    const observed = await editor();
    return (
      JSON.stringify(observed.queuedTitles) === JSON.stringify([lastName]) &&
      (await queuedName(lastName)) === lastName &&
      (await findControl(`${queue} button`, "Open")) &&
      (await findControl(`${queue} button`, "Dismiss"))
    );
  }

  await openInitialBank(currentName, "001", 2);
  await waitFor(
    "the broken bank first in the remaining queue",
    async () =>
      (await queuedName(brokenName)) === `${brokenName} (1 more)` &&
      (await findControl(`${queue} button`, "Open")),
  );
  breadcrumbs = (await editor()).breadcrumbs;
  assert(Array.isArray(breadcrumbs) && breadcrumbs.at(-1) === currentName);
  await stageGold("1,234");
  await applyGold();
  await waitFor("the dirty current bank with one undoable edit", () =>
    retained("1,234", true, true, false),
  );
  await assertInputsUnchanged();

  stage("Opening the malformed queued bank after actual native Discard.");
  await click(`${queue} button`, "Open");
  await discardOpen();
  await waitFor(
    "the XML error, retained dirty current bank and sole last request",
    async () => {
      const observed = await editor();
      return (
        observed.queuedStatus.length === 1 &&
        observed.queuedStatus[0] ===
          "The bank XML could not be opened safely." &&
        (await retained("1,234", true, true, false)) &&
        (await lastOnly())
      );
    },
  );
  await assertInputsUnchanged();

  await clickButton("Undo");
  await waitFor(
    "the original clean current bank after one Undo",
    async () =>
      (await retained("001", false, false, true)) && (await lastOnly()),
  );
  await clickButton("Redo");
  await waitFor(
    "the same dirty current bank after one Redo",
    async () =>
      (await retained("1,234", true, true, false)) && (await lastOnly()),
  );
  await assertInputsUnchanged();
  await click(`${queue} button`, "Dismiss");
  await waitFor(
    "the empty queue with the dirty current bank retained",
    async () =>
      (await content(queue)) === null &&
      (await retained("1,234", true, true, false)),
  );
  await assertInputsUnchanged();
  stage(
    "Malformed request consumed once; remaining request dismissed; dirty edit and Undo/Redo retained.",
  );
}
