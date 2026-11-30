import assert from "node:assert/strict";

const initial =
  '<Bank><Section name="Player"><Key name="Gold"><Value int="001"/></Key><Key name="Rank"><Value int="002"/></Key></Section></Bank>';

function checkBeforeUnloadHandler(page, guarded) {
  return page.waitForFunction(
    (expected) =>
      !window.dispatchEvent(new Event("beforeunload", { cancelable: true })) ===
      expected,
    guarded,
  );
}

export async function verifyBulkDraftNavigation(page, chooseBank) {
  const open = page.getByRole("button", { name: "Open Bank…", exact: true });
  const save = page.getByRole("button", { name: "Save As…", exact: true });
  const undo = page.getByRole("button", { name: "Undo", exact: true });
  const apply = page.getByRole("button", { name: "Apply edits", exact: true });
  const title = page.getByRole("heading", { name: "BulkDraft.SC2Bank" });
  const dirty = page.getByRole("status").filter({ hasText: "Unsaved changes" });
  const bulk = page.getByRole("textbox", { name: "Set value for 2 rows" });
  const discard = page.getByRole("button", { name: "Discard bulk input" });
  const stage = page.getByRole("button", { name: "Stage values", exact: true });
  const gold = page.getByRole("textbox", { name: "Gold · Value value" });
  const rank = page.getByRole("textbox", { name: "Rank · Value value" });
  const select = (name) =>
    page.getByRole("checkbox", { name: `Select ${name} · Value`, exact: true });

  await open.waitFor();
  await chooseBank("BulkDraft.SC2Bank", initial);
  await title.waitFor();
  await checkBeforeUnloadHandler(page, false);
  await select("Gold").check();
  await select("Rank").check();
  await bulk.fill("1,234");
  assert.equal(await gold.inputValue(), "001");
  assert.equal(await rank.inputValue(), "002");
  assert.equal(await apply.count(), 0);
  assert.equal(await dirty.count(), 0);
  assert(
    await open.isDisabled(),
    "Unstaged bulk input must protect a clean bank from replacement",
  );
  assert(await save.isDisabled(), "Unstaged bulk input must block output");
  await checkBeforeUnloadHandler(page, true);

  await page.getByText("Local banks", { exact: true }).click();
  await page
    .getByLabel("Select local bank files", { exact: true })
    .setInputFiles({
      name: "Replacement.SC2Bank",
      mimeType: "application/octet-stream",
      buffer: Buffer.from(initial.replace('int="001"', 'int="007"')),
    });
  const replacement = page.getByRole("button", {
    name: "Replacement.SC2Bank",
    exact: true,
  });
  await replacement.waitFor();
  assert(await replacement.isDisabled());
  await title.waitFor();
  await page.getByText("Local banks", { exact: true }).click();

  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await checkBeforeUnloadHandler(page, true);
  await page.getByRole("button", { name: "Back to editor" }).click();
  const rawView = page.getByRole("tab", { name: "Raw View" });
  await rawView.click();
  const raw = page.getByRole("textbox", { name: "Bank XML" });
  await raw.waitFor();
  assert.equal(await raw.textContent(), initial);
  assert(await save.isDisabled());
  await page.getByRole("tab", { name: "Table View" }).click();
  await bulk.waitFor();
  assert.equal(await bulk.inputValue(), "1,234");

  await select("Rank").uncheck();
  await bulk.waitFor({ state: "hidden" });
  await checkBeforeUnloadHandler(page, true);
  await discard.click();
  await checkBeforeUnloadHandler(page, false);
  await select("Rank").check();
  assert.equal(await bulk.inputValue(), "");

  await bulk.fill("1,234");
  await stage.click();
  await apply.waitFor();
  assert.equal(await discard.count(), 0);
  assert.equal(await bulk.inputValue(), "1,234");
  assert.equal(await dirty.count(), 0);
  await checkBeforeUnloadHandler(page, true);

  await bulk.fill("");
  await checkBeforeUnloadHandler(page, true);
  assert(await save.isDisabled());
  await discard.click();
  assert.equal(await bulk.inputValue(), "1,234");
  await apply.click();
  await dirty.waitFor();
  await rawView.click();
  await raw.waitFor();
  assert.equal(
    await raw.textContent(),
    initial
      .replace('int="001"', 'int="1234"')
      .replace('int="002"', 'int="1234"'),
  );
  await undo.click();
  await dirty.waitFor({ state: "hidden" });
  assert.equal(await raw.textContent(), initial);
  await checkBeforeUnloadHandler(page, false);
  await page.getByText("Local banks", { exact: true }).click();
  await replacement.click();
  await page.getByRole("heading", { name: "Replacement.SC2Bank" }).waitFor();
  assert.equal(await discard.count(), 0);
}
