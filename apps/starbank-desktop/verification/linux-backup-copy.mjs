import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { lstat, readdir, readFile, writeFile } from "node:fs/promises";
import { basename, dirname, isAbsolute, join } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);
const commandTimeout = 5_000;
const cliOutputLimit = 64 * 1024;
const sourceName = "BackupSource.SC2Bank";
const outputName = "Selected backup copy.SC2Bank";
const picker = "dialog:has(#backup-picker-title)";
const bank = (value) =>
  Buffer.from(
    `<Bank><Section name="Player"><Key name="Gold"><Value int="${value}"/></Key></Section></Bank>`,
  );

async function snapshot(path) {
  const info = await lstat(path, { bigint: true });
  assert(
    info.isFile() && !info.isSymbolicLink(),
    "Expected an owned regular fixture file.",
  );
  assert(
    info.size <= BigInt(cliOutputLimit),
    "The fixture file exceeded its bound.",
  );
  return {
    bytes: await readFile(path),
    device: info.dev,
    inode: info.ino,
    mode: info.mode,
    modified: info.mtimeNs,
    changed: info.ctimeNs,
  };
}

/** Seeds a real adjacent catalog before the installed application observes the source. */
export async function prepareBackupCopyFixture(cli, directory) {
  assert(isAbsolute(cli) && isAbsolute(directory));
  const source = join(directory, sourceName);
  const output = join(directory, outputName);
  async function report(command, args) {
    const { stdout } = await run(
      cli,
      ["--json", "backup", command, source, ...args],
      {
        encoding: "utf8",
        timeout: commandTimeout,
        killSignal: "SIGKILL",
        maxBuffer: cliOutputLimit,
      },
    );
    const reply = JSON.parse(stdout);
    assert.equal(reply.schema_version, 1);
    assert.equal(reply.command, `backup_${command}`);
    return reply.result;
  }
  await writeFile(source, bank("001"), { flag: "wx" });
  const originalNames = await readdir(directory);
  const created = await report("create", []);
  assert.equal(created.path.lossless, true);
  assert.equal(created.health, "verified");
  const backup = created.path.display;
  assert(isAbsolute(backup));
  assert.equal(dirname(backup), directory);
  assert.notEqual(backup, source);
  const addedNames = (await readdir(directory)).filter(
    (name) => !originalNames.includes(name),
  );
  assert.equal(
    addedNames.length,
    2,
    "The native catalog must publish one snapshot/sidecar pair.",
  );
  assert(addedNames.includes(basename(backup)));
  const sidecar = join(
    directory,
    addedNames.find((name) => name !== basename(backup)),
  );
  assert(
    sidecar.endsWith(".bak.json"),
    "The other native-created file must be the metadata sidecar.",
  );
  assert.deepEqual(await readFile(backup), bank("001"));
  assert.equal(created.byte_length, bank("001").length);
  assert.equal(
    created.sha256,
    createHash("sha256").update(bank("001")).digest("hex"),
  );

  await writeFile(source, bank("007"));
  const listing = await report("list", ["--verify"]);
  assert.equal(listing.rejected_metadata, 0);
  assert.deepEqual(listing.backups, [created]);
  const preserved = await Promise.all(
    [source, backup, sidecar].map(async (path) => [path, await snapshot(path)]),
  );
  const names = (await readdir(directory)).sort();
  return {
    source,
    sourceName,
    output,
    backupName: basename(backup),
    async assertUnchanged(exported = false) {
      for (const [path, expected] of preserved)
        assert.deepEqual(await snapshot(path), expected);
      assert.deepEqual(
        (await readdir(directory)).sort(),
        exported ? [...names, outputName].sort() : names,
      );
      if (exported) {
        const info = await lstat(output, { bigint: true });
        assert(info.isFile() && !info.isSymbolicLink());
        assert(
          !preserved.some(
            ([, entry]) =>
              entry.device === info.dev && entry.inode === info.ino,
          ),
          "The exported bank must be an independent file.",
        );
        assert.deepEqual(await readFile(output), bank("001"));
      }
    },
  };
}

export async function verifyInstalledBackupCopy({
  controls,
  waitFor,
  fixture,
  cancelChooser,
  chooseDestination,
  waitForChooserReleased,
}) {
  const { click, clickButton, clickTab, content, evaluate, tableValue } =
    controls;
  await controls.openInitialBank(fixture.sourceName, "007");
  await controls.stageGold("009", { hasQueuedOpen: false });
  await controls.applyGold();
  async function retained(value, dirty) {
    return (
      (await content(".document-editor h1")) === fixture.sourceName &&
      (await tableValue()) === value &&
      Boolean(await content(".editor-dirty-status")) === dirty &&
      Boolean(await controls.findControl("button", dirty ? "Undo" : "Redo"))
    );
  }
  async function openCopyPicker() {
    await click('button[aria-label="More save options"]', null);
    const restoreAvailable = await evaluate(
      `return Array.from(document.querySelectorAll('[role="menuitem"]')).some(item => item.textContent.trim() === "Restore Backup…");`,
    );
    assert.equal(
      restoreAvailable,
      false,
      "Linux replacement must remain unavailable.",
    );
    await click('[role="menuitem"]', "Bank Backups…");
    await waitFor("the verified native catalog record", () =>
      evaluate(
        `
      const dialog = document.querySelector(arguments[0]);
      if (!dialog?.open || dialog.querySelector("h2")?.textContent.trim() !== "Bank Backups") return false;
      const records = Array.from(dialog.querySelectorAll("fieldset label"));
      const radio = records[0]?.querySelector('input[type="radio"]');
      return records.length === 1 && records[0].querySelector("span.block")?.textContent === arguments[1] &&
        /Bank folder\\s*·\\s*Verified/.test(records[0].textContent) && radio?.checked && !radio.disabled &&
        !Array.from(dialog.querySelectorAll("button")).some(button => /Restore/.test(button.textContent));
    `,
        picker,
        fixture.backupName,
      ),
    );
    await click(`${picker} button`, "Save a Copy…");
  }
  await openCopyPicker();
  await cancelChooser();
  await waitForChooserReleased();
  await waitFor("the dirty current bank after native backup-copy Cancel", () =>
    retained("009", true),
  );
  await fixture.assertUnchanged();
  await openCopyPicker();
  await chooseDestination();
  await waitFor("the exact independent backup-copy output", async () => {
    try {
      return (await readFile(fixture.output)).equals(bank("001"));
    } catch (error) {
      if (error.code === "ENOENT") return false;
      throw error;
    }
  });
  await waitFor(
    "the backup-copy receipt and retained dirty bank",
    async () =>
      (await content(".editor-status"))?.includes(
        `Saved backup copy ${outputName}.`,
      ) && (await retained("009", true)),
  );
  await waitForChooserReleased();
  await fixture.assertUnchanged(true);
  await clickTab("Raw View");
  await waitFor("the complete dirty XML after backup export", () =>
    evaluate(
      "return document.querySelector('[aria-label=\"Bank XML\"]')?.textContent === arguments[0];",
      bank("009").toString(),
    ),
  );
  await clickTab("Table View");
  await clickButton("Undo");
  await waitFor("the original live bank after one retained Undo", () =>
    retained("007", false),
  );
  await clickButton("Redo");
  await waitFor("the dirty edit restored by Redo after backup export", () =>
    retained("009", true),
  );
  await fixture.assertUnchanged(true);
  console.log(
    "Linux installed backup-copy: real verified catalog, native Cancel/Accept, exact independent001 output, live007 and dirty009/history retained; replacement unavailable.",
  );
}
