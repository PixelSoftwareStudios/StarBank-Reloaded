import assert from "node:assert/strict";

export const desktopTouchViewport = { width: 390, height: 640 };
const boundsTolerance = 1;
const pointerLimit = 12;
const mapRepairReason =
  "Map repair is unavailable until archive writes are qualified.";
const actionCommands = [
  "create_batch_backup",
  "pick_external_bank_to_resign",
  "export_external_signed_bank",
  "export_active_backup",
  "restore_active_bank",
  "save_active_bank",
  "save_bank_as",
  "export_bank_copy",
  "open_bank",
  "reveal_active_bank",
];

// Chromium touch emulation with synthetic Tauri IPC; no native or physical-touch claim.
export async function verifyDesktopToolsTouch(page, bridge) {
  const unexpected = [];
  for (const event of ["download", "filechooser"])
    page.on(event, () => unexpected.push(event));
  assert(
    await page.evaluate(
      () =>
        navigator.maxTouchPoints > 0 && matchMedia("(pointer: coarse)").matches,
    ),
  );
  await page.evaluate((limit) => {
    window.fixtureToolsTouch = [];
    window.addEventListener(
      "pointerdown",
      (event) => {
        if (window.fixtureToolsTouch.length < limit)
          window.fixtureToolsTouch.push([event.pointerType, event.isTrusted]);
      },
      { capture: true },
    );
  }, pointerLimit);
  const tab = (name) => page.getByRole("tab", { name, exact: true });
  const raw = page.getByRole("textbox", {
    name: "Bank XML",
    includeHidden: true,
  });
  await tab("Raw View").tap();
  await raw.waitFor();
  await tab("Table View").tap();
  const snapshot = async () => ({
    name: await page.locator(".document-editor h1").textContent(),
    tab: await page.getByRole("tab", { selected: true }).textContent(),
    value: await page.getByRole("table").getByRole("textbox").inputValue(),
    dirty: await page.locator(".editor-dirty-status").textContent(),
    raw: await raw.textContent(),
    wire: structuredClone(bridge.wireRequests),
    actions: actionCommands.map((command) => [
      command,
      bridge.callsFor(command),
    ]),
  });
  const before = await snapshot();
  assert.equal(before.value, "002");
  assert(before.dirty?.includes("Unsaved changes"));
  const tools = page.getByRole("button", { name: "Tools", exact: true });
  await tools.tap();
  const menu = page.getByRole("menu");
  await menu.waitFor();
  assert.equal(await menu.getByRole("menuitem").count(), 4);
  const mapRepair = menu.getByRole("menuitem", {
    name: "Unprotect external map file…",
    exact: true,
  });
  assert(await mapRepair.isDisabled());
  await menu.getByText(mapRepairReason, { exact: true }).waitFor();
  const described = await mapRepair.evaluate((element) =>
    (element.getAttribute("aria-describedby") ?? "")
      .split(/\s+/u)
      .filter(Boolean)
      .map(
        (id) => element.ownerDocument.getElementById(id)?.textContent ?? null,
      ),
  );
  assert.deepEqual(described, [mapRepairReason]);
  const popup = await menu.boundingBox();
  assert(popup && popup.width > 0 && popup.height > 0);
  assert(popup.x >= -boundsTolerance && popup.y >= -boundsTolerance);
  assert(popup.x + popup.width <= desktopTouchViewport.width + boundsTolerance);
  assert(
    popup.y + popup.height <= desktopTouchViewport.height + boundsTolerance,
  );
  const outside = await page.evaluate(() => {
    const editor = document.querySelector(".document-editor");
    if (!editor) return null;
    const bounds = editor.getBoundingClientRect();
    const inset = 4;
    const x = bounds.left + inset;
    const y = Math.min(bounds.bottom, innerHeight) - inset;
    const target = document.elementFromPoint(x, y);
    return x > 0 &&
      y > 0 &&
      x < innerWidth &&
      y < innerHeight &&
      target?.closest(".document-editor") &&
      !target.closest(
        'button,input,select,textarea,a,label,summary,[role="menu"],[contenteditable="true"]',
      )
      ? { x, y }
      : null;
  });
  assert(
    outside,
    "Touch dismissal must target a neutral editor surface outside the Tools popup",
  );
  await page.touchscreen.tap(outside.x, outside.y);
  await menu.waitFor({ state: "hidden" });
  assert.deepEqual(await snapshot(), before);
  assert(
    await page.getByRole("button", { name: "Undo", exact: true }).isEnabled(),
  );
  assert.equal(await page.getByRole("dialog").count(), 0);
  const pointers = await page.evaluate(() => window.fixtureToolsTouch);
  assert(pointers.length >= 4 && pointers.length < pointerLimit);
  assert(pointers.every(([type, trusted]) => type === "touch" && trusted));
  assert.deepEqual(unexpected, []);
}
