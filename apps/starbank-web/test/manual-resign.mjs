import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";

const NAME = "ManualBank.SC2Bank";
const LARGE_INTEGER = "9007199254740993";
const INITIAL =
  "<?xml version=\"1.0\"?><Bank version = '1'><Section name = \"Player\"><Key name='Gold'><Value int = '001'/></Key></Section><!-- exact untouched bytes --></Bank>";
const DIRTY = INITIAL.replace("int = '001'", `int = '${LARGE_INTEGER}'`);
const CONTEXT = {
  author: "1-S2-1-44",
  player: "2-S2-1-123",
  bank_name: "ManualBank",
};
// Independent fixed preimage: context, section/key names, element/type and exact
// numeric lexeme. XML trivia and the absent stored signature contribute no bytes.
const SIGNATURE = createHash("sha1")
  .update(
    `${CONTEXT.author}${CONTEXT.player}${CONTEXT.bank_name}PlayerGoldValueint${LARGE_INTEGER}`,
    "ascii",
  )
  .digest("hex")
  .toUpperCase();
const SIGNED = DIRTY.replace(
  "</Bank>",
  `<Signature value="${SIGNATURE}"/></Bank>`,
);
const MAX_TRACE_RECORDS = 128;
const TIMEOUT_MS = 10_000;

async function observeRealWorker(page) {
  await page.addInitScript(
    ({ limit }) => {
      const fixture = { trace: [], source: undefined, truncated: false };
      globalThis.starbankManualResignFixture = fixture;
      document.addEventListener(
        "change",
        (event) => {
          if (
            event.target instanceof HTMLInputElement &&
            event.target.getAttribute("aria-label") === "Bank file"
          )
            fixture.source = event.target.files?.[0];
        },
        true,
      );
      const BrowserWorker = globalThis.Worker;
      globalThis.Worker = class extends BrowserWorker {
        #requests = new Map();

        constructor(url, options) {
          super(url, options);
          this.addEventListener("message", ({ data }) => {
            if (data.kind !== "response") return;
            const request = this.#requests.get(data.id);
            this.#requests.delete(data.id);
            if (!request) return;
            const reply = JSON.parse(data.control);
            if (fixture.trace.length === limit) {
              fixture.truncated = true;
              return;
            }
            fixture.trace.push({
              kind: request.command.kind,
              context: request.command.payload?.context,
              expectedRevision: request.expected_revision,
              documentId: reply.document_id,
              revision: reply.revision,
              resultKind: reply.result.kind,
              errorCode: reply.result.payload.code,
              signatureStatus: reply.result.payload.signature_status,
              byteLength: data.bytes?.byteLength ?? null,
            });
          });
        }

        postMessage(request, transfer) {
          this.#requests.set(request.id, JSON.parse(request.control));
          super.postMessage(request, transfer);
        }
      };
    },
    { limit: MAX_TRACE_RECORDS },
  );
}

async function lastCommand(page, kind) {
  const record = await page.evaluate(
    (command) =>
      globalThis.starbankManualResignFixture.trace
        .filter((entry) => entry.kind === command)
        .at(-1),
    kind,
  );
  assert(record, `Real WASM must receive ${kind}`);
  return record;
}

function assertReadOnly(record, baseline) {
  assert.equal(record.documentId, baseline.documentId);
  assert.equal(record.expectedRevision, baseline.revision);
  assert.equal(record.revision, baseline.revision);
  assert.equal(record.byteLength, null);
}

export async function verifyManualResign(browser, url, bankPicker) {
  const page = await browser.newPage({
    viewport: { width: 900, height: 700 },
    acceptDownloads: true,
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.setDefaultTimeout(TIMEOUT_MS);
  try {
    await observeRealWorker(page);
    await page.goto(url);
    await bankPicker(page)(NAME, INITIAL);
    await page.getByRole("heading", { name: NAME, exact: true }).waitFor();
    const button = (name) => page.getByRole("button", { name, exact: true });
    const rawTab = page.getByRole("tab", { name: "Raw View", exact: true });
    const tableTab = page.getByRole("tab", { name: "Table View", exact: true });
    const raw = page.getByRole("textbox", { name: "Bank XML", exact: true });
    const sheet = page.getByRole("dialog", {
      name: "Re-sign external bank",
      exact: true,
    });
    const author = sheet.getByLabel("Map author handle", { exact: true });
    const player = sheet.getByLabel("Player handle", { exact: true });
    const bankName = sheet.getByLabel("Bank name without extension", {
      exact: true,
    });
    const check = sheet.getByRole("button", {
      name: "Check signature",
      exact: true,
    });
    const cancel = sheet.getByRole("button", { name: "Cancel", exact: true });
    const unsigned = sheet
      .getByRole("status")
      .filter({ hasText: "This bank has no stored signature." });
    async function expectXml(expected) {
      await rawTab.click();
      await raw.waitFor();
      assert.equal(await raw.textContent(), expected);
      await tableTab.click();
    }
    async function openSheet() {
      await button("More save options").click();
      await page
        .getByRole("menuitem", { name: "Re-sign Bank", exact: true })
        .click();
      await sheet.waitFor();
      assert.deepEqual(
        await Promise.all([
          author.inputValue(),
          player.inputValue(),
          bankName.inputValue(),
        ]),
        ["", "", ""],
      );
      assert.equal(await sheet.getByRole("alert").count(), 0);
      assert.equal(await sheet.getByRole("status").count(), 0);
    }
    async function fillContext(context = CONTEXT) {
      await author.fill(context.author);
      await player.fill(context.player);
      await bankName.fill(context.bank_name);
    }

    const autoResign = page.getByLabel("Auto re-sign banks on save", {
      exact: true,
    });
    await autoResign.uncheck();
    const value = page.getByRole("textbox", {
      name: /^Gold(?: · Value)? value$/,
    });
    await value.focus();
    await value.fill(LARGE_INTEGER);
    await button("Apply edits").click();
    await expectXml(DIRTY);
    const dirtyRevision = await lastCommand(page, "set_values");

    await openSheet();
    await fillContext({ ...CONTEXT, author: "invalid-author" });
    await check.click();
    await sheet.getByRole("alert").waitFor();
    const rejected = await lastCommand(page, "check_signature");
    assert.equal(rejected.resultKind, "error");
    assert.match(rejected.errorCode, /context/);
    assertReadOnly(rejected, dirtyRevision);
    await cancel.click();
    await expectXml(DIRTY);

    await openSheet();
    await fillContext();
    await check.click();
    await unsigned.waitFor();
    const checkedUnsigned = await lastCommand(page, "check_signature");
    assert.equal(checkedUnsigned.signatureStatus, "unsigned");
    assertReadOnly(checkedUnsigned, dirtyRevision);
    await bankName.fill("ChangedContext");
    assert.equal(
      await unsigned.count(),
      0,
      "Editing context retires its old check",
    );
    await cancel.click();
    await expectXml(DIRTY);

    await openSheet();
    await fillContext();
    await sheet
      .getByRole("button", { name: "Re-sign in editor", exact: true })
      .click();
    await sheet.waitFor({ state: "hidden" });
    await expectXml(SIGNED);
    const signedRevision = await lastCommand(page, "resign");
    assert.deepEqual(signedRevision.context, CONTEXT);
    assert.equal(signedRevision.documentId, dirtyRevision.documentId);
    assert(BigInt(signedRevision.revision) > BigInt(dirtyRevision.revision));
    await page
      .getByText("Signing context required to verify", { exact: true })
      .waitFor();
    assert.equal(await autoResign.isChecked(), false);
    await button("Undo").click();
    await expectXml(DIRTY);
    await button("Redo").click();
    await expectXml(SIGNED);
    const redoRevision = await lastCommand(page, "redo");

    await openSheet();
    await fillContext();
    await check.click();
    await sheet
      .getByRole("status")
      .filter({ hasText: "The stored signature matches this context." })
      .waitFor();
    assertReadOnly(await lastCommand(page, "check_signature"), redoRevision);
    await player.fill("2-S2-1-124");
    assert.equal(await sheet.getByRole("status").count(), 0);
    await check.click();
    await sheet
      .getByRole("status")
      .filter({ hasText: "The stored signature does not match this context." })
      .waitFor();
    assertReadOnly(await lastCommand(page, "check_signature"), redoRevision);
    await cancel.click();
    await expectXml(SIGNED);

    await button("Save As…").click();
    const output = page.getByRole("dialog", {
      name: "Save a bank copy",
      exact: true,
    });
    assert.equal(
      await output.getByLabel("Re-sign this copy").isChecked(),
      false,
    );
    await output
      .getByRole("button", { name: "Prepare download", exact: true })
      .click();
    const copyEvent = page.waitForEvent("download");
    await output
      .getByRole("link", { name: `Download ${NAME}`, exact: true })
      .click();
    const copy = await copyEvent;
    const prepared = await lastCommand(page, "prepare");
    assert.equal(prepared.context, undefined);
    assert.equal(prepared.signatureStatus, "missing_context");
    assert.equal(copy.suggestedFilename(), NAME);
    assert.deepEqual(await readFile(await copy.path()), Buffer.from(SIGNED));
    await output.getByRole("button", { name: "Back", exact: true }).click();
    await output
      .getByRole("button", { name: "Prepare opening backup", exact: true })
      .click();
    const backupEvent = page.waitForEvent("download");
    await output.getByRole("link", { name: /\.sc2bank\.bak$/i }).click();
    const backup = await backupEvent;
    assert.deepEqual(await readFile(await backup.path()), Buffer.from(INITIAL));
    await output.getByRole("button", { name: "Close", exact: true }).click();
    assert.deepEqual(
      await page.evaluate(async () =>
        Array.from(
          new Uint8Array(
            await globalThis.starbankManualResignFixture.source.arrayBuffer(),
          ),
        ),
      ),
      Array.from(Buffer.from(INITIAL)),
    );
    assert.equal(
      await page.evaluate(
        () => globalThis.starbankManualResignFixture.truncated,
      ),
      false,
    );
    assert.deepEqual(errors, []);
    console.log(
      "Real WASM explicit Re-sign Bank: independent SHA-1, read-only checks, blank/canceled context, auto-resign off, exact unrelated bytes, signature-only Undo/Redo and unchanged opening/source.",
    );
  } finally {
    await page.close();
  }
}
