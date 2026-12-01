import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { bankPicker, startServer, verifyPreferences } from "./browser.mjs";
import {
  observeBrowserPhases,
  saveMenuAssertionPaths,
  verifySaveMenu,
} from "./save-menu.mjs";

const supported = ["chromium", "firefox"];
const viewport = { width: 1280, height: 720 };
const name = "Synthetic.SC2Bank";
const initial =
  '<?xml version="1.0"?>\r\n<Bank version="1"><Section name="Player"><Key name="Gold"><Value int="001"/></Key></Section><!-- synthetic --></Bank>\r\n';
const committed = initial.replace('int="001"', 'int="1000000"');
const rawDraft = committed
  .replaceAll("\r\n", "")
  .replace("synthetic", "raw draft exported");
const timeout = 10_000;
const pageErrorLimit = 8;
const errorTextLimit = 400;

export async function verifyIsolatedSaveMenu(engine, assertionPath = "batch") {
  assert(supported.includes(engine), "Unknown isolated browser requested");
  assert(
    saveMenuAssertionPaths.includes(assertionPath),
    "Unknown isolated save-menu assertion path",
  );
  const playwright = await import(
    process.env.STARBANK_TEST_PLAYWRIGHT_MODULE ?? "playwright"
  );
  const browser = await playwright[engine].launch({ timeout: 15_000 });
  const server = await startServer();
  let context;
  let phases;
  try {
    context = await browser.newContext({ viewport, acceptDownloads: true });
    phases = observeBrowserPhases(
      browser,
      context,
      `${engine}: isolated save menu (${assertionPath})`,
    );
    await context.addInitScript(() => {
      document.addEventListener(
        "change",
        (event) => {
          if (
            event.target instanceof HTMLInputElement &&
            event.target.getAttribute("aria-label") === "Bank file"
          )
            globalThis.fixtureSaveMenuSource = event.target.files?.[0];
        },
        true,
      );
      Object.defineProperty(navigator, "clipboard", {
        value: {
          write: () =>
            Promise.reject(
              new DOMException("Denied by the test", "NotAllowedError"),
            ),
        },
      });
    });
    const page = await context.newPage();
    page.setDefaultTimeout(timeout);
    const errors = [];
    page.on("pageerror", (error) => {
      if (errors.length < pageErrorLimit)
        errors.push(error.message.slice(0, errorTextLimit));
    });
    phases.phase("isolated: main page created");
    await page.goto(server.url);
    await page
      .getByRole("button", { name: "Open Bank…", exact: true })
      .waitFor();
    await verifyPreferences(page);
    phases.phase("isolated: matching full-workflow preferences complete");
    await server.stop();
    await bankPicker(page)(name, initial);
    await page.getByRole("heading", { name, exact: true }).waitFor();
    const value = page.getByRole("textbox", {
      name: "Gold · Value value",
      exact: true,
    });
    await value.fill("1,000,000");
    await page
      .getByRole("button", { name: "Apply edits", exact: true })
      .click();
    const dirty = page
      .getByRole("status")
      .filter({ hasText: "Unsaved changes" });
    await dirty.waitFor();
    phases.phase("isolated: dirty value committed");
    await page.getByRole("tab", { name: "Raw View", exact: true }).click();
    const raw = page.getByRole("textbox", { name: "Bank XML", exact: true });
    await raw.waitFor();
    await raw.press("ControlOrMeta+a");
    await page.keyboard.insertText(rawDraft);
    await page
      .getByText("Unapplied Raw View changes", { exact: true })
      .waitFor();
    assert.equal(await raw.textContent(), rawDraft);
    phases.phase("isolated: valid unapplied Raw draft entered");
    await verifySaveMenu(page, phases.phase, assertionPath);
    const copy = page.getByRole("dialog", {
      name: "Copy bank XML",
      exact: true,
    });
    await copy.waitFor();
    assert.equal(
      await copy.getByLabel("Prepared bank XML").inputValue(),
      rawDraft,
    );
    await copy.getByRole("button", { name: "Close", exact: true }).click();
    await copy.waitFor({ state: "hidden" });
    await dirty.waitFor();
    const source = await page.evaluate(async () => {
      const file = globalThis.fixtureSaveMenuSource;
      return {
        name: file.name,
        bytes: Array.from(new Uint8Array(await file.arrayBuffer())),
      };
    });
    assert.equal(source.name, name);
    assert.deepEqual(Buffer.from(source.bytes), Buffer.from(initial));
    phases.phase("isolated: exact clipboard and immutable source checked");
    await page.getByRole("button", { name: "Save As…", exact: true }).click();
    const save = page.getByRole("dialog", {
      name: "Save a bank copy",
      exact: true,
    });
    await save
      .getByRole("button", { name: "Prepare opening backup", exact: true })
      .click();
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      save.getByRole("link", { name: /\.sc2bank\.bak$/ }).click(),
    ]);
    assert.match(
      download.suggestedFilename(),
      /^Synthetic_\d{8}_\d{6}\.sc2bank\.bak$/,
    );
    assert.deepEqual(
      await readFile(await download.path()),
      Buffer.from(initial),
    );
    await save.getByRole("button", { name: "Close", exact: true }).click();
    await save.waitFor({ state: "hidden" });
    await dirty.waitFor();
    assert.deepEqual(errors, []);
    phases.phase("isolated: opening backup checked; complete");
    console.log(
      `${engine} ${browser.version()} isolated two-item save menu (${assertionPath}) passed at 1280×720 with full preferences, dirty committed value, unapplied Raw draft, exact clipboard/source/opening bytes. Earlier picker, recovery and export history was excluded.`,
    );
  } catch (error) {
    phases?.failure(error);
    throw error;
  } finally {
    phases?.dispose();
    await context?.close();
    await server.stop();
    await browser.close();
  }
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  assert(
    process.argv.length <= 4,
    "Pass an optional browser name and save-menu assertion path",
  );
  await verifyIsolatedSaveMenu(
    process.argv[2] ?? "firefox",
    process.argv[3] ?? "batch",
  );
}
