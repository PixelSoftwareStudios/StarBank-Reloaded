import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const currentName = "Read current.SC2Bank";
const replacementName = "Read replacement.SC2Bank";
const competingName = "Read competing.SC2Bank";
const initial =
  '<?xml version="1.0"?>\r\n<Bank><Section name="Player"><Key name="Gold"><Value int="001"/></Key></Section></Bank>\r\n';
const edited = initial.replace('int="001"', 'int="002"');
const replacement = initial.replace('int="001"', 'int="007"');

async function installReadFault(context) {
  await context.addInitScript(
    ({ replacementName }) => {
      const trace = { reads: [], commands: [], held: false };
      globalThis.fixtureOpenRead = trace;
      const read = File.prototype.arrayBuffer;
      let holdNext = true;
      File.prototype.arrayBuffer = function () {
        trace.reads.push(this.name);
        if (this.name !== replacementName || !holdNext) return read.call(this);
        holdNext = false;
        trace.held = true;
        return new Promise((_, reject) => {
          globalThis.fixtureRejectOpenRead = () => {
            trace.held = false;
            reject(
              new DOMException("Synthetic unreadable file", "NotReadableError"),
            );
          };
        });
      };
      const BrowserWorker = globalThis.Worker;
      globalThis.Worker = class extends BrowserWorker {
        postMessage(request, transfer) {
          const { command, document_id, expected_revision } = JSON.parse(
            request.control,
          );
          trace.commands.push({
            kind: command.kind,
            document_id,
            expected_revision,
          });
          super.postMessage(request, transfer);
        }
      };
    },
    { replacementName },
  );
}

function trace(page) {
  return page.evaluate(() => globalThis.fixtureOpenRead);
}

function opens(observed) {
  return observed.commands.filter(({ kind }) => kind === "open");
}

export async function verifyOpenReadFailure(
  browser,
  url,
  bankPicker,
  viewport,
) {
  const context = await browser.newContext({ viewport, acceptDownloads: true });
  try {
    await installReadFault(context);
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.setDefaultTimeout(10_000);
    await page.goto(url);
    const pick = bankPicker(page);
    const button = (name) => page.getByRole("button", { name, exact: true });
    const status = (text) => page.getByRole("status").filter({ hasText: text });
    const current = page.getByRole("heading", {
      name: currentName,
      exact: true,
    });
    const gold = page.getByRole("textbox", {
      name: "Gold · Value value",
      exact: true,
    });
    const dirty = status("Unsaved changes");
    const guard = page.getByRole("dialog", {
      name: "Unsaved bank changes",
      exact: true,
    });
    await button("Open Bank…").waitFor();
    await pick(currentName, initial);
    await current.waitFor();
    await gold.fill("002");
    await button("Apply edits").click();
    await dirty.waitFor();

    await page.getByText("Local banks", { exact: true }).click();
    await page
      .getByLabel("Select local bank files", { exact: true })
      .setInputFiles({
        name: competingName,
        mimeType: "application/octet-stream",
        buffer: Buffer.from(replacement),
      });
    const competing = page
      .getByRole("list", { name: "Local bank list" })
      .getByRole("button", { name: competingName, exact: true });
    await competing.waitFor();
    const before = await trace(page);
    assert.deepEqual(before.reads, [currentName]);
    assert.equal(opens(before).length, 1);

    await pick(replacementName, replacement);
    await guard.waitFor();
    assert.deepEqual((await trace(page)).reads, before.reads);
    await guard
      .getByRole("button", { name: "Discard and open", exact: true })
      .click();
    await page.waitForFunction(() => globalThis.fixtureOpenRead.held);
    await guard.waitFor({ state: "hidden" });
    const held = await trace(page);
    assert.deepEqual(held.reads, [currentName, replacementName]);
    assert.deepEqual(opens(held), opens(before));
    await current.waitFor();
    await dirty.waitFor();
    await page.getByRole("cell", { name: "002", exact: true }).waitFor();
    assert(await button("Open Bank…").isDisabled());
    assert(await competing.isDisabled());

    // Synthetic DOM drop exercises the disabled import surface without native drag claims.
    assert.equal(
      await page.locator(".document-editor").evaluate(
        (element, { name, xml }) => {
          const transfer = new DataTransfer();
          transfer.items.add(new File([xml], name));
          return !element.dispatchEvent(
            new DragEvent("drop", {
              bubbles: true,
              cancelable: true,
              dataTransfer: transfer,
            }),
          );
        },
        { name: competingName, xml: replacement },
      ),
      true,
    );
    // Deliver a real pointer click while preserving the disabled control's native behavior.
    await competing.click({ force: true });
    const competed = await trace(page);
    assert.deepEqual(competed.reads, held.reads);
    assert.deepEqual(opens(competed), opens(before));
    await current.waitFor();
    await dirty.waitFor();

    await page.evaluate(() => globalThis.fixtureRejectOpenRead());
    await status(
      "The bank file could not be read. Select it again and retry.",
    ).waitFor();
    await page.waitForFunction(() => {
      const open = document.querySelector('input[aria-label="Bank file"]');
      return open instanceof HTMLInputElement && !open.disabled;
    });
    await current.waitFor();
    await dirty.waitFor();
    assert.equal(await gold.inputValue(), "002");
    const failed = await trace(page);
    assert.deepEqual(failed.reads, held.reads);
    assert.deepEqual(opens(failed), opens(before));
    assert.equal(await competing.isDisabled(), false);

    await page.getByRole("tab", { name: "Raw View", exact: true }).click();
    const xml = page.getByRole("textbox", { name: "Bank XML", exact: true });
    await xml.waitFor();
    assert.deepEqual(
      await xml.locator(".cm-line").allTextContents(),
      edited.split("\r\n"),
    );
    await button("Save As…").click();
    const save = page.getByRole("dialog", {
      name: "Save a bank copy",
      exact: true,
    });
    await save.getByLabel("Re-sign this copy", { exact: true }).uncheck();
    await save
      .getByRole("button", { name: "Prepare download", exact: true })
      .click();
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      save
        .getByRole("link", { name: `Download ${currentName}`, exact: true })
        .click(),
    ]);
    assert.deepEqual(
      await readFile(await download.path()),
      Buffer.from(edited),
    );
    await save.getByRole("button", { name: "Close", exact: true }).click();
    await save.waitFor({ state: "hidden" });

    await button("Undo").click();
    await page.waitForFunction(
      (expected) =>
        Array.from(
          document.querySelectorAll('[aria-label="Bank XML"] .cm-line'),
          (line) => line.textContent,
        ).join("\n") === expected,
      initial.replaceAll("\r\n", "\n"),
    );
    await dirty.waitFor({ state: "hidden" });
    await button("Redo").click();
    await page.waitForFunction(
      (expected) =>
        Array.from(
          document.querySelectorAll('[aria-label="Bank XML"] .cm-line'),
          (line) => line.textContent,
        ).join("\n") === expected,
      edited.replaceAll("\r\n", "\n"),
    );
    await dirty.waitFor();
    assert.deepEqual(opens(await trace(page)), opens(before));

    await pick(replacementName, replacement);
    await guard.waitFor();
    assert.deepEqual((await trace(page)).reads, held.reads);
    await guard
      .getByRole("button", { name: "Discard and open", exact: true })
      .click();
    await page
      .getByRole("heading", { name: replacementName, exact: true })
      .waitFor();
    await page.getByRole("tab", { name: "Table View", exact: true }).click();
    await gold.waitFor();
    assert.equal(await gold.inputValue(), "007");
    assert.equal(await dirty.count(), 0);
    const retried = await trace(page);
    assert.deepEqual(retried.reads, [
      currentName,
      replacementName,
      replacementName,
    ]);
    assert.equal(opens(retried).length, 2);
    assert.deepEqual(errors, []);
    console.log(
      "Synthetic file-read failure retained the dirty bank and history, blocked competing DOM drop/library imports, and retried after renewed consent.",
    );
  } finally {
    await context.close();
  }
}
