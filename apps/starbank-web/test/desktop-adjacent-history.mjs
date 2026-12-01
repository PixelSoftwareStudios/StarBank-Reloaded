import assert from "node:assert/strict";

// Synthetic Tauri IPC only; these cases do not qualify native Windows storage or UI.
export const adjacentHistoryCapabilityCases = [
  { value: true },
  { value: true, scope: "adjacent_and_default_managed" },
  { value: false },
  { value: "true" },
  { error: "Synthetic adjacent-history capability refusal." },
];

export async function verifyAdjacentHistory(
  page,
  bridge,
  capability,
  verifiedBackupId,
) {
  const button = (name) => page.getByRole("button", { name, exact: true });
  const field = page.getByRole("table").getByRole("textbox");
  const dirty = page.locator(".editor-dirty-status");
  const heading = await page.locator(".document-editor h1").textContent();
  const dirtyText = await dirty.textContent();
  const tab = (name) => page.getByRole("tab", { name, exact: true });
  await tab("Raw View").click();
  const raw = page.getByRole("textbox", { name: "Bank XML", exact: true });
  await raw.waitFor();
  const rawText = await raw.textContent();
  await tab("Table View").click();
  await page.waitForFunction(
    () => window.fixtureBrowseCapabilityReplied === true,
  );
  assert.deepEqual(bridge.callsFor("can_browse_bank_backups"), [{}]);
  assert.deepEqual(bridge.callsFor("can_export_bank"), [{}]);
  assert(await button("Save As…").isEnabled());
  assert.equal(await button("Save").count(), 0);
  assert.equal(await button("Save w/ Backup").count(), 0);

  async function retained() {
    assert.equal(
      await page.locator(".document-editor h1").textContent(),
      heading,
    );
    assert.equal(await field.inputValue(), "002");
    assert.equal(await dirty.textContent(), dirtyText);
    assert(await button("Undo").isEnabled());
  }
  async function openHistory(empty = false) {
    await button("More save options").click();
    assert.equal(
      await page
        .getByRole("menuitem", { name: "Restore Backup…", exact: true })
        .count(),
      0,
    );
    const history = page.getByRole("menuitem", {
      name: "Bank Backups…",
      exact: true,
    });
    if (capability.value !== true) {
      assert.equal(await history.count(), 0);
      await page.keyboard.press("Escape");
      return null;
    }
    await history.click();
    const dialog = page.getByRole("dialog", {
      name: "Bank Backups",
      exact: true,
    });
    await dialog.waitFor();
    await dialog
      .getByText(
        capability.scope === "adjacent_and_default_managed"
          ? "Backups in this bank’s folder and StarBank’s default Backups folder are shown."
          : "Only backups in this bank’s folder are shown.",
        { exact: true },
      )
      .waitFor();
    assert.equal(
      await dialog
        .getByText("Some managed backup folders are unavailable.", {
          exact: true,
        })
        .count(),
      0,
    );
    if (empty) {
      assert.equal(await dialog.getByRole("radio").count(), 0);
      await dialog
        .getByText("No recorded backups were found for this bank.", {
          exact: true,
        })
        .waitFor();
      assert(
        await dialog
          .getByRole("button", { name: "Save a Copy…", exact: true })
          .isDisabled(),
      );
      return dialog;
    }
    assert.equal(await dialog.getByRole("radio").count(), 2);
    assert(
      await dialog
        .getByRole("radio", { name: /Unavailable\.SC2Bank/ })
        .isDisabled(),
    );
    assert(
      await dialog
        .getByRole("radio", { name: /Verified\.SC2Bank/ })
        .isChecked(),
    );
    assert.equal(
      await dialog
        .getByText(
          capability.scope === "adjacent_and_default_managed"
            ? /Managed · Verified/
            : /Bank folder · Verified/,
        )
        .count(),
      1,
    );
    assert.equal(
      await dialog.getByRole("button", { name: /Restore/ }).count(),
      0,
    );
    return dialog;
  }

  const dialog = await openHistory();
  if (dialog) {
    await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
    await dialog.waitFor({ state: "hidden" });
    assert.deepEqual(bridge.callsFor("export_active_backup"), []);
    await retained();
    for (const { reply, message } of [
      { reply: { value: null } },
      {
        reply: {
          error: {
            write_rejected: "Synthetic adjacent backup output refusal.",
          },
        },
        message:
          "The export was refused. Synthetic adjacent backup output refusal.",
      },
      {
        reply: {
          error: {
            active_write_rejected:
              "The bank changed while this operation was pending.",
          },
        },
        message:
          "The bank operation was refused. The bank changed while this operation was pending.",
      },
      {
        reply: { value: "Backup Copy.SC2Bank" },
        message: "Saved backup copy Backup Copy.SC2Bank.",
      },
    ]) {
      bridge.replyToNextBackupCopy(reply);
      const picker = await openHistory();
      const listed = bridge.callsFor("list_active_backups").at(-1);
      const request = bridge.wireRequests.findLast(
        (item) => item.expected_revision !== undefined,
      );
      assert.equal(listed.target.documentId, request.document_id);
      assert.equal(listed.target.revision, request.expected_revision);
      assert.match(listed.target.requestId, /^desktop-\d+$/);
      const count = bridge.callsFor("export_active_backup").length;
      await picker
        .getByRole("button", { name: "Save a Copy…", exact: true })
        .click();
      await page.waitForFunction(() => !document.querySelector("dialog[open]"));
      if (message) {
        await page
          .getByRole("status")
          .filter({
            hasText: message,
          })
          .waitFor();
      } else {
        await button("More save options").click({ trial: true });
      }
      assert.deepEqual(bridge.callsFor("export_active_backup").slice(count), [
        { target: listed.target, backupId: verifiedBackupId },
      ]);
      await retained();
    }
    const exports = bridge.callsFor("export_active_backup");
    bridge.emptyBackupHistory();
    const empty = await openHistory(true);
    await empty.getByRole("button", { name: "Cancel", exact: true }).click();
    await empty.waitFor({ state: "hidden" });
    assert.deepEqual(bridge.callsFor("export_active_backup"), exports);
    await retained();
  } else {
    assert.deepEqual(bridge.callsFor("list_active_backups"), []);
    assert.deepEqual(bridge.callsFor("export_active_backup"), []);
    await retained();
  }
  await tab("Raw View").click();
  await raw.waitFor();
  assert.equal(await raw.textContent(), rawText);
  await tab("Table View").click();
  await retained();
  for (const command of [
    "save_active_bank",
    "save_bank_as",
    "restore_active_bank",
    "review_active_backup",
    "read_backup_preferences",
    "choose_backup_location",
    "set_backup_retention",
  ])
    assert.deepEqual(bridge.callsFor(command), []);
}
