import assert from "node:assert/strict";

export const batchBackupCapabilityCases = [
  { value: "adjacent_only", delayed: true },
  { value: "adjacent_and_default_managed" },
  { value: "managed_and_adjacent" },
  { value: "unavailable" },
  { value: "adjacent" },
  { error: "Synthetic batch capability refusal." },
];

export function createBatchCapabilityReply(testCase) {
  let release;
  const response = testCase.error
    ? { error: testCase.error }
    : { value: testCase.value };
  const reply = testCase.delayed
    ? new Promise((resolve) => {
        release = () => resolve(response);
      })
    : response;
  return { reply, release };
}

export async function verifyBatchBackupCapability(
  page,
  bridge,
  testCase,
  capabilityReply,
) {
  const tools = page.getByRole("button", { name: "Tools", exact: true });
  const menuItem = (name) => page.getByRole("menuitem", { name, exact: true });
  const all = menuItem("Back up all bank files");
  const selected = menuItem("Back up selected map");
  await tools.waitFor();
  await page.getByRole("button", { name: /Synthetic Map/ }).waitFor();
  await page.waitForFunction(
    () => window.fixtureBatchCapabilityRequested === true,
  );
  if (testCase.delayed) {
    await tools.click();
    await all.waitFor();
    assert(await all.isDisabled());
    assert(await selected.isDisabled());
    await page.keyboard.press("Escape");
    capabilityReply.release();
  }
  await page.waitForFunction(
    () => window.fixtureBatchCapabilityReplied === true,
  );
  const ready =
    testCase.value === "adjacent_only" ||
    testCase.value === "adjacent_and_default_managed" ||
    testCase.value === "managed_and_adjacent";
  await tools.click();
  await all.waitFor();
  if (!ready) {
    assert(await all.isDisabled());
    assert(await selected.isDisabled());
    await page
      .getByText("Batch backup is unavailable on this platform.", {
        exact: true,
      })
      .first()
      .waitFor();
    await page.keyboard.press("Escape");
    assert.deepEqual(bridge.callsFor("create_batch_backup"), []);
  } else {
    await all.and(page.locator(':not([aria-disabled="true"])')).waitFor();
    await page.evaluate(() => {
      const bridge = window.__TAURI_INTERNALS__;
      const invoke = bridge.invoke;
      window.fixtureBatchCapabilityRuns = [];
      bridge.invoke = async function (command, args) {
        if (command === "create_batch_backup") {
          window.fixtureBatchCapabilityRuns.push(args);
          return {
            runId: null,
            entries: [
              {
                bankId: "bank-a",
                name: "Synthetic.SC2Bank",
                outcome: "created",
                backupName: "Synthetic.SC2Bank.bak",
              },
            ],
            created: 1,
            failed: 0,
            skipped: 0,
          };
        }
        return invoke.call(this, command, args);
      };
    });
    await all.click();
    const placement = page.getByRole("combobox", {
      name: "Backup location",
      exact: true,
    });
    await placement.waitFor();
    const adjacentOnly = testCase.value === "adjacent_only";
    const adjacentDefault = testCase.value !== "managed_and_adjacent";
    assert.equal(
      await placement.inputValue(),
      adjacentDefault ? "adjacent" : "managed",
    );
    assert.deepEqual(
      await placement
        .locator("option")
        .evaluateAll((options) => options.map((option) => option.value)),
      adjacentOnly ? ["adjacent"] : ["managed", "adjacent"],
    );
    if (!adjacentOnly) await placement.selectOption("managed");
    await page.getByRole("button", { name: "Back up", exact: true }).click();
    const report = page.getByRole("dialog", {
      name: "Backup results",
      exact: true,
    });
    await report.waitFor();
    await report.getByRole("cell", { name: /^Created/ }).waitFor();
    await report.getByText("Synthetic.SC2Bank.bak", { exact: true }).waitFor();
    await report.getByRole("button", { name: "Close", exact: true }).click();
    await report.waitFor({ state: "hidden" });

    await page.getByRole("button", { name: /Synthetic Map/ }).click();
    await tools.click();
    await selected.click();
    await placement.waitFor();
    assert.equal(
      await placement.inputValue(),
      adjacentDefault ? "adjacent" : "managed",
      "fresh dialogs reset placement after an explicit Managed run",
    );
    if (!adjacentOnly) await placement.selectOption("adjacent");
    assert.equal(await placement.inputValue(), "adjacent");
    await page.getByRole("button", { name: "Back up", exact: true }).click();
    await report.waitFor();
    await report.getByRole("button", { name: "Close", exact: true }).click();
    await report.waitFor({ state: "hidden" });
    assert.deepEqual(
      await page.evaluate(() => window.fixtureBatchCapabilityRuns),
      [
        {
          scope: { kind: "all" },
          placement: adjacentOnly ? "adjacent" : "managed",
        },
        { scope: { kind: "map", id: "map-a" }, placement: "adjacent" },
      ],
    );
  }
  assert.deepEqual(bridge.callsFor("can_export_bank"), [{}]);
  assert.deepEqual(bridge.callsFor("batch_backup_capability"), [{}]);
  for (const command of [
    "read_backup_preferences",
    "choose_backup_location",
    "set_backup_retention",
    "list_active_backups",
    "restore_active_bank",
    "save_active_bank",
  ]) {
    assert.deepEqual(
      bridge.callsFor(command),
      [],
      `${command} must keep its independent gate`,
    );
  }
}
