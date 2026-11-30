import assert from "node:assert/strict";

const deletedValue = "<Value int = '0007'/>";
const deletedKey = `<Key name='Deleted'>${deletedValue}</Key>`;
const siblingKey = "<Key name='Sibling'><Value int='0002'/></Key>";
const playerSection = `<Section name='Player'>${deletedKey}${siblingKey}</Section>`;
export const removedOccurrenceBank = `<Bank><!-- exact opening -->${playerSection}<Section name='Other'><Key name='Kept'><Value int='0003'/></Key></Section></Bank>`;
const siblingEdited = removedOccurrenceBank.replace("int='0002'", "int='0042'");
const deletedWithSiblingEdit = siblingEdited.replace(deletedValue, "");

export async function verifyRemovedOccurrenceRevert(
  page,
  chooseBank,
  name = "RemovedRevert.SC2Bank",
) {
  await chooseBank(name, removedOccurrenceBank);
  await page.getByRole("heading", { name, exact: true }).waitFor();
  const button = (label) =>
    page.getByRole("button", { name: label, exact: true });
  const diff = page.getByRole("dialog", {
    name: "Changes since opening",
    exact: true,
  });
  const rawTab = page.getByRole("tab", { name: "Raw View", exact: true });
  const tableTab = page.getByRole("tab", { name: "Table View", exact: true });
  const xml = page.getByRole("textbox", { name: "Bank XML", exact: true });
  const field = (key) =>
    page.getByRole("textbox", {
      name: new RegExp(`^${key}(?: · Value)? value$`),
    });
  const revert = (kind, path) =>
    diff.getByRole("button", { name: `Revert ${kind} ${path}`, exact: true });
  async function expectXml(expected) {
    await rawTab.click();
    await xml.waitFor();
    assert.equal(await xml.textContent(), expected);
    await tableTab.click();
  }
  async function remove(action, section, key) {
    await button("Edit structure…").click();
    const form = page.getByRole("dialog", {
      name: "Edit bank structure",
      exact: true,
    });
    await form
      .getByLabel("Action", { exact: true })
      .selectOption({ label: action });
    await form
      .getByLabel("Section", { exact: true })
      .selectOption({ label: section });
    if (key)
      await form
        .getByLabel("Key", { exact: true })
        .selectOption({ label: key });
    if (action === "Delete value")
      await form
        .getByLabel("Value element", { exact: true })
        .selectOption({ label: "Value" });
    const confirmation = page.waitForEvent("dialog");
    const submitted = form
      .getByRole("button", { name: action, exact: true })
      .click();
    const prompt = await confirmation;
    assert.equal(prompt.type(), "confirm");
    await prompt.accept();
    await submitted;
    await form.waitFor({ state: "hidden" });
  }
  async function restore(kind, path) {
    await revert(kind, path).click();
    await diff.waitFor({ state: "hidden" });
  }

  await remove("Delete value", "Player", "Deleted");
  const sibling = field("Sibling");
  await sibling.focus();
  await sibling.fill("0042");
  await button("Apply edits").click();
  await expectXml(deletedWithSiblingEdit);
  await button("Changes…").click();
  await revert("value", "Player › Deleted › Value").waitFor();
  await restore("value", "Player › Deleted › Value");
  await expectXml(siblingEdited);
  const restoredValue = field("Deleted");
  await restoredValue.focus();
  assert.equal(await restoredValue.inputValue(), "0007");
  await sibling.focus();
  assert.equal(await sibling.inputValue(), "0042");
  await button("Undo").click();
  await expectXml(deletedWithSiblingEdit);

  await remove("Delete key", "Player", "Deleted");
  const keyRemoved = siblingEdited.replace(deletedKey, "");
  await expectXml(keyRemoved);
  await button("Changes…").click();
  assert.equal(await revert("value", "Player › Deleted › Value").count(), 0);
  await revert("key", "Player › Deleted").waitFor();
  await restore("key", "Player › Deleted");
  await expectXml(siblingEdited);
  await button("Undo").click();
  await expectXml(keyRemoved);

  await remove("Delete section", "Player");
  await page
    .getByRole("navigation", { name: "Bank sections", exact: true })
    .getByRole("button", { name: "Other", exact: true })
    .click();
  const kept = field("Kept");
  await kept.focus();
  await kept.fill("0066");
  await button("Apply edits").click();
  const otherEdited = removedOccurrenceBank.replace("int='0003'", "int='0066'");
  const sectionRemoved = otherEdited.replace(playerSection, "");
  await expectXml(sectionRemoved);
  await button("Changes…").click();
  assert.equal(await revert("value", "Player › Deleted › Value").count(), 0);
  assert.equal(await revert("key", "Player › Deleted").count(), 0);
  await revert("section", "Player").waitFor();
  await restore("section", "Player");
  await expectXml(otherEdited);
  await button("Undo").click();
  await expectXml(sectionRemoved);

  await rawTab.click();
  const rawReplacement = removedOccurrenceBank.replace(
    "exact opening",
    "explicit raw replacement",
  );
  await xml.fill(rawReplacement);
  await button("Apply XML").click();
  await tableTab.click();
  await button("Changes…").click();
  await diff.waitFor();
  assert.equal(await diff.getByRole("button", { name: /^Revert / }).count(), 0);
  await diff.getByRole("button", { name: "Close", exact: true }).click();
  await expectXml(rawReplacement);
  console.log(
    "Real WASM restored removed value/key/section occurrences with exact opening lexemes, retained unrelated edits and single-step undo, and withheld child/raw replacement revert actions.",
  );
}

export async function verifyRemovedOccurrenceRevertBrowser(
  browser,
  url,
  bankPicker,
) {
  const page = await browser.newPage({ viewport: { width: 900, height: 700 } });
  try {
    await page.goto(url);
    await verifyRemovedOccurrenceRevert(page, bankPicker(page));
  } finally {
    await page.close();
  }
}
