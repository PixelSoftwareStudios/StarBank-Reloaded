import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";

const bankName = "legacy-fixture.SC2Bank";
const contextRequired = "profile_context_required";
const authorHandle = "9-S2-1-123";
const renamedProfiles = [
  "My profile.yaml",
  "銀行.yaml",
  `${"x".repeat(129)}.yaml`,
];
const profileReplyTimeout = 10_000;
const legacyDefinition = new URL(
  "../../../crates/domain/starbank-profiles/tests/fixtures/legacy.yaml",
  import.meta.url,
);

export function createDesktopProfileImportFixture() {
  let wrongScope;
  return {
    name: bankName,
    bank: Buffer.from(
      '<Bank><Section name="Counts"><Key name="coins"><Value int="0001"/></Key><Key name="hints"><Value int="0"/></Key><Key name="display"><Value string="Synthetic"/></Key></Section></Bank>',
    ),
    changeNextReplyScope(field, value, message) {
      assert.equal(wrongScope, undefined);
      wrongScope = { field, value, message };
    },
    transformReply(request, reply) {
      if (!wrongScope || request.command.kind !== "profile_load") return reply;
      const { field, value, message } = wrongScope;
      wrongScope = undefined;
      const control = JSON.parse(reply.control);
      assert.equal(control.result.kind, "error");
      assert.equal(control.result.payload.code, contextRequired);
      control[field] = value;
      control.result.payload.message = message;
      return { ...reply, control: JSON.stringify(control) };
    },
  };
}

function assertUnchangedBank(engine, target, bytes) {
  const reply = engine.dispatch(
    JSON.stringify({
      schema_version: 1,
      request_id: "legacy-profile-verification",
      document_id: target.document_id,
      expected_revision: target.expected_revision,
      command: { kind: "raw" },
    }),
  );
  try {
    const control = JSON.parse(reply.take_control());
    assert.equal(control.result.kind, "raw");
    assert.equal(control.revision, target.expected_revision);
    assert.deepEqual(Buffer.from(reply.take_bytes()), bytes);
  } finally {
    reply.free();
  }
}

export async function verifyDesktopProfileImport(
  page,
  engine,
  bridge,
  fixture,
) {
  const button = (name) => page.getByRole("button", { name, exact: true });
  await button("Open Bank…").click();
  await page
    .getByRole("heading", { name: fixture.name, exact: true })
    .waitFor();
  const active = bridge.wireRequests.findLast(
    ({ command }) => command.kind === "raw_text",
  );
  assert(active);

  const openProfilePicker = () =>
    page.getByText("Bank profile", { exact: true }).click();
  await openProfilePicker();
  const author = page.getByLabel("Map author handle supplied by you");
  const simple = page.getByRole("tab", { name: "Simple View", exact: true });
  const fileInput = page.getByLabel("Bank profile file", { exact: true });
  const status = page.locator(".editor-status");
  const yaml = await readFile(legacyDefinition);
  const load = (name = "legacy.yaml") =>
    fileInput.setInputFiles({
      name,
      mimeType: "application/yaml",
      buffer: yaml,
    });

  for (const [field, value, message] of [
    [
      "document_id",
      "different-document",
      "Profile reply used a different document.",
    ],
    ["revision", "9", "Profile reply used a different revision."],
  ]) {
    fixture.changeNextReplyScope(field, value, message);
    await load();
    await status.filter({ hasText: message }).waitFor();
    assert.equal(await author.count(), 0);
    assert.equal(await simple.count(), 0);
  }

  await load();
  await author.waitFor();
  assert.equal(await simple.count(), 0);
  assertUnchangedBank(engine, active, fixture.bank);
  await author.fill(authorHandle);
  await load();
  await simple.waitFor();
  const coins = page.getByRole("textbox", { name: "Coins", exact: true });
  await coins.waitFor();
  assert.equal(await coins.inputValue(), "0001");
  assert.equal(await author.count(), 0);
  assertUnchangedBank(engine, active, fixture.bank);
  const attempts = bridge.wireRequests.filter(
    ({ command }) => command.kind === "profile_load",
  );
  assert.equal(attempts.length, 4);
  for (const attempt of attempts) {
    assert.equal(attempt.document_id, active.document_id);
    assert.equal(attempt.expected_revision, active.expected_revision);
  }
  assert.deepEqual(attempts[3].command.payload, {
    format: "legacy_yaml",
    profile_id: "legacy",
    identity: { author: authorHandle, bank_name: "legacy-fixture" },
  });

  for (const name of renamedProfiles) {
    await button("Clear profile").click();
    await simple.waitFor({ state: "detached" });
    await load(name);
    await author.waitFor();
    assert.equal(await simple.count(), 0);
    assertUnchangedBank(engine, active, fixture.bank);
    await author.fill(authorHandle);
    await load(name);
    await simple.waitFor();
    await coins.waitFor();
    assert.equal(await coins.inputValue(), "0001");
    assert.equal(await author.count(), 0);
    const request = bridge.wireRequests.findLast(
      ({ command }) => command.kind === "profile_load",
    );
    assert.deepEqual(request.command.payload, {
      format: "legacy_yaml",
      identity: { author: authorHandle, bank_name: "legacy-fixture" },
    });
    const snapshot = engine.dispatch(
      JSON.stringify({
        schema_version: 1,
        request_id: "renamed-profile-id",
        document_id: active.document_id,
        expected_revision: active.expected_revision,
        command: { kind: "profile_snapshot" },
      }),
    );
    try {
      const reply = JSON.parse(snapshot.take_control());
      assert.equal(reply.result.kind, "profile");
      assert.equal(reply.result.payload.status, "matched");
      assert.equal(
        reply.result.payload.profile_id,
        `legacy-${createHash("sha256").update(yaml).digest("hex")}`,
      );
    } finally {
      snapshot.free();
    }
    assertUnchangedBank(engine, active, fixture.bank);
  }

  const tabs = page.getByRole("tablist", { name: "Bank views", exact: true });
  const table = page.getByRole("tab", { name: "Table View", exact: true });
  const focused = page.locator(":focus");
  const held = bridge.holdNextProfileClearReply();
  try {
    await button("Clear profile").click();
    let timeout;
    try {
      await Promise.race([
        held.started,
        new Promise((_, reject) => {
          timeout = setTimeout(
            () => reject(new Error("The profile-clear reply was not held.")),
            profileReplyTimeout,
          );
        }),
      ]);
    } finally {
      clearTimeout(timeout);
    }
    await simple.click();
    await simple.and(focused).waitFor();
    assert.equal(await simple.getAttribute("aria-selected"), "true");
    const repeatedMouseDown = await simple.evaluateHandle((tab) => {
      const observed = { event: null, stop: () => {} };
      const capture = (event) => {
        observed.event = event;
      };
      tab.addEventListener("mousedown", capture, { capture: true, once: true });
      observed.stop = () => tab.removeEventListener("mousedown", capture, true);
      return observed;
    });
    try {
      await simple.click();
      assert.deepEqual(
        await repeatedMouseDown.evaluate(({ event }) => ({
          trusted: event?.isTrusted,
          prevented: event?.defaultPrevented,
          button: event?.button,
          buttons: event?.buttons,
        })),
        { trusted: true, prevented: false, button: 0, buttons: 1 },
        "A repeated primary tab click must preserve the native mouse-down default.",
      );
      await simple.and(focused).waitFor();
      assert.equal(await simple.getAttribute("aria-selected"), "true");
    } finally {
      try {
        await repeatedMouseDown.evaluate((observed) => observed.stop());
      } finally {
        await repeatedMouseDown.dispose();
      }
    }
    assert.equal(await tabs.getAttribute("tabindex"), "0");
    assertUnchangedBank(engine, active, fixture.bank);
  } finally {
    held.release();
  }
  await simple.waitFor({ state: "detached" });
  await tabs.and(page.locator('[tabindex="0"]')).waitFor();
  assert.equal(await table.getAttribute("aria-selected"), "true");
  await page
    .getByRole("heading", { name: fixture.name, exact: true })
    .waitFor();
  const clear = bridge.wireRequests.findLast(
    ({ command }) => command.kind === "profile_clear",
  );
  assert.equal(clear.document_id, active.document_id);
  assert.equal(clear.expected_revision, active.expected_revision);
  assertUnchangedBank(engine, active, fixture.bank);
  const picker = page.locator(".profile-picker");
  assert.notEqual(await picker.getAttribute("open"), null);
  const summary = picker.locator(":scope > summary");
  await summary.click();
  await summary.and(focused).waitFor();
  assert.equal(await picker.getAttribute("open"), null);
  assert.equal(await tabs.getAttribute("tabindex"), "0");
  await page.keyboard.press("Tab");
  try {
    await table.and(focused).waitFor();
  } catch (cause) {
    const focus = await page.evaluate(() => {
      const node = document.activeElement;
      const list = document.querySelector(
        '[role="tablist"][aria-label="Bank views"]',
      );
      return {
        tag: node?.tagName,
        role: node?.getAttribute("role"),
        name:
          node?.getAttribute("aria-label") ||
          node?.textContent.trim().slice(0, 80),
        listTabIndex: list?.tabIndex,
        tabs: Array.from(
          list?.querySelectorAll('[role="tab"]') || [],
          (tab) => [
            tab.textContent.trim(),
            tab.tabIndex,
            tab.getAttribute("aria-selected"),
          ],
        ),
      };
    });
    throw new Error(
      `The first Tab entry must reach the surviving Table trigger: ${JSON.stringify(focus)}`,
      { cause },
    );
  }
  assert.equal(await tabs.getAttribute("tabindex"), "0");
  assert.equal(await page.locator(".editor-dirty-status").count(), 0);
  assertUnchangedBank(engine, active, fixture.bank);
  await openProfilePicker();
  await load();
  await author.waitFor();
  await button("Open Bank…").click();
  await page
    .getByRole("heading", { name: "Replacement-2.SC2Bank", exact: true })
    .waitFor();
  await openProfilePicker();
  assert.equal(await author.count(), 0);
}

export async function verifyBrowserLegacyFilenames(page, chooseBank) {
  const fixture = createDesktopProfileImportFixture();
  await chooseBank(fixture.name, fixture.bank.toString());
  await page
    .getByRole("heading", { name: fixture.name, exact: true })
    .waitFor();
  await page.getByText("Bank profile", { exact: true }).click();
  const yaml = await readFile(legacyDefinition);
  const simple = page.getByRole("tab", { name: "Simple View", exact: true });
  for (const name of renamedProfiles) {
    await page
      .getByLabel("Map author handle supplied by you")
      .fill(authorHandle);
    await page.getByLabel("Bank profile file", { exact: true }).setInputFiles({
      name,
      mimeType: "application/yaml",
      buffer: yaml,
    });
    await simple.click();
    const coins = page.getByRole("textbox", { name: "Coins", exact: true });
    await coins.waitFor();
    assert.equal(await coins.inputValue(), "0001");
    await page.getByRole("tab", { name: "Raw View", exact: true }).click();
    const xml = page.getByRole("textbox", { name: "Bank XML", exact: true });
    await xml.waitFor();
    assert.equal(await xml.textContent(), fixture.bank.toString());
    assert.equal(await page.locator(".editor-dirty-status").count(), 0);
    await page
      .getByRole("button", { name: "Clear profile", exact: true })
      .click();
    await simple.waitFor({ state: "detached" });
  }
}
