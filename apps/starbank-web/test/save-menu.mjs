import assert from "node:assert/strict";

const traceLimit = 64;
const failureTextLimit = 1_200;
const pageStateLimit = 8;
export const saveMenuAssertionPaths = ["batch", "named_items"];

export function observeBrowserPhases(browser, context, label) {
  const started = performance.now();
  const records = [];
  const pages = new Map();
  let lastPhase = "observer attached";
  let dropped = 0;
  let nextPageId = 0;
  const record = (event, pageId) => {
    if (records.length === traceLimit) {
      records.shift();
      dropped += 1;
    }
    records.push({
      event,
      during: lastPhase,
      pageId,
      elapsedMs: Math.round(performance.now() - started),
      connected: browser.isConnected(),
      trackedPages: pages.size,
      pages: Array.from(pages, ([page, entry]) => ({
        id: entry.id,
        closed: page.isClosed(),
      })).slice(-pageStateLimit),
    });
  };
  const attachPage = (page) => {
    if (pages.has(page)) return;
    const id = ++nextPageId;
    const onCrash = () => record("page crash", id);
    const onClose = () => {
      record("page closed", id);
      page.off("crash", onCrash);
      page.off("close", onClose);
      pages.delete(page);
    };
    pages.set(page, { id, onCrash, onClose });
    page.on("crash", onCrash);
    page.on("close", onClose);
    record("page attached", id);
  };
  const onDisconnected = () => record("browser disconnected");
  for (const page of context.pages()) attachPage(page);
  context.on("page", attachPage);
  browser.on("disconnected", onDisconnected);
  let disposed = false;
  return {
    phase(value) {
      lastPhase = value;
      record("phase");
    },
    failure(error) {
      record("failure");
      console.log(
        "Browser phase failure",
        JSON.stringify({
          label,
          lastPhase,
          dropped,
          records,
          error: String(error).slice(0, failureTextLimit),
        }),
      );
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      context.off("page", attachPage);
      browser.off("disconnected", onDisconnected);
      for (const [page, { onCrash, onClose }] of pages) {
        page.off("crash", onCrash);
        page.off("close", onClose);
      }
      pages.clear();
    },
  };
}

export async function verifySaveMenu(
  page,
  phase = () => {},
  assertionPath = "batch",
) {
  assert(
    saveMenuAssertionPaths.includes(assertionPath),
    "Unknown save-menu assertion path",
  );
  phase("save menu: entry");
  const trigger = page.getByRole("button", {
    name: "More save options",
    exact: true,
  });
  const menu = page.getByRole("menu", {
    name: "More save options",
    exact: true,
  });
  const copy = menu.getByRole("menuitem", {
    name: "Copy bank XML to clipboard",
    exact: true,
  });
  const help = page.getByRole("tooltip").filter({
    hasText: "Choose how to save or copy the open bank",
  });

  await page.mouse.move(1, 1);
  await trigger.hover();
  phase("save menu: hovered");
  await help.waitFor();
  phase("save menu: tooltip shown");
  await page.mouse.move(0, 0);
  await help.waitFor({ state: "hidden" });
  phase("save menu: tooltip hidden");

  phase("save menu: before first ArrowDown");
  await trigger.press("ArrowDown");
  phase("save menu: first ArrowDown returned");
  await copy.waitFor();
  if (assertionPath === "batch") {
    phase("save menu: Copy visible, before text collection");
    assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), [
      "Copy bank XML to clipboard",
      "Re-sign Bank",
    ]);
    phase("save menu: text collection passed");
  } else {
    phase("save menu: Copy visible, before named-item count");
    const items = menu.getByRole("menuitem");
    assert.equal(await items.count(), 2);
    phase("save menu: named-item count passed");
    await copy.and(items.nth(0)).waitFor();
    phase("save menu: named Copy at first position visible");
    assert.equal(await copy.textContent(), "Copy bank XML to clipboard");
    phase("save menu: scalar Copy text passed");
    const resign = menu.getByRole("menuitem", {
      name: "Re-sign Bank",
      exact: true,
    });
    await resign.and(items.nth(1)).waitFor();
    phase("save menu: named Re-sign at second position visible");
    assert.equal(await resign.textContent(), "Re-sign Bank");
    phase("save menu: scalar Re-sign text passed");
  }
  const triggerBounds = await trigger.boundingBox();
  const menuBounds = await menu.boundingBox();
  assert(triggerBounds && menuBounds);
  assert(
    menuBounds.y + menuBounds.height <= triggerBounds.y + 1,
    "The save menu should open above its trigger",
  );
  phase("save menu: geometry passed");
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "hidden" });
  phase("save menu: first Escape closed");
  await page.waitForFunction(() =>
    document.activeElement?.matches('button[aria-label="More save options"]'),
  );
  await page.locator(".document-editor h1").evaluate((heading) => {
    heading.setAttribute("tabindex", "-1");
    heading.focus();
    heading.removeAttribute("tabindex");
  });
  await trigger.focus();
  await help.waitFor();
  phase("save menu: restored trigger tooltip shown");

  await trigger.click();
  await menu.waitFor();
  await page.locator(".document-editor h1").click();
  await menu.waitFor({ state: "hidden" });
  phase("save menu: outside click closed");

  phase("save menu: before second ArrowDown");
  await trigger.press("ArrowDown");
  await copy.waitFor();
  await page.keyboard.press("Home");
  await copy.and(page.locator(":focus")).waitFor();
  phase("save menu: Home focused Copy");
  await page.keyboard.press("Enter");
  await menu.waitFor({ state: "hidden" });
  phase("save menu: clipboard activation returned");
}
