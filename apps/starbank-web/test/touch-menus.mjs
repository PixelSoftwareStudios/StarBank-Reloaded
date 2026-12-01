import assert from "node:assert/strict";

const viewport = { width: 390, height: 640 };
const boundsTolerance = 1;
const outsideInset = 2;
const pointerLimit = 32;
const initial =
  '<Bank><Section name="Player"><Key name="Gold"><Value int="001"/></Key></Section></Bank>';
const edited = initial.replace('int="001"', 'int="1234"');

export async function verifyTouchMenus(browser, url, bankPicker) {
  const context = await browser.newContext({ viewport, hasTouch: true });
  try {
    await context.addInitScript((limit) => {
      window.fixtureTouch = { commands: [], pointers: [] };
      const BrowserWorker = globalThis.Worker;
      globalThis.Worker = class extends BrowserWorker {
        postMessage(request, transfer) {
          window.fixtureTouch.commands.push(request.control);
          super.postMessage(request, transfer);
        }
      };
      window.addEventListener(
        "pointerdown",
        (event) => {
          if (window.fixtureTouch.pointers.length < limit)
            window.fixtureTouch.pointers.push([
              event.pointerType,
              event.isTrusted,
            ]);
        },
        true,
      );
    }, pointerLimit);
    const page = await context.newPage();
    const unexpected = [];
    page.setDefaultTimeout(10_000);
    for (const event of ["pageerror", "download", "filechooser"])
      page.on(event, () => unexpected.push(event));
    await page.goto(url);
    assert(
      await page.evaluate(
        () =>
          navigator.maxTouchPoints > 0 &&
          matchMedia("(pointer: coarse)").matches,
      ),
    );
    await bankPicker(page)("Touch.SC2Bank", initial);
    await page
      .getByRole("heading", { name: "Touch.SC2Bank", exact: true })
      .waitFor();
    const button = (name) => page.getByRole("button", { name, exact: true });
    const tab = (name) => page.getByRole("tab", { name, exact: true });
    const raw = page.getByRole("textbox", {
      name: "Bank XML",
      includeHidden: true,
    });
    const dirty = page
      .getByRole("status")
      .filter({ hasText: "Unsaved changes" });
    await page
      .getByRole("textbox", { name: "Gold · Value value", exact: true })
      .fill("1,234");
    await button("Apply edits").tap();
    await dirty.waitFor();
    await tab("Raw View").tap();
    await raw.waitFor();
    assert.equal(await raw.textContent(), edited);
    await tab("Table View").tap();
    const state = async () => ({
      title: await page.locator(".document-editor h1").textContent(),
      view: await page.getByRole("tab", { selected: true }).textContent(),
      xml: await raw.textContent(),
      dirty: await dirty.count(),
      commands: await page.evaluate(() => window.fixtureTouch.commands),
    });
    const before = await state();
    const trigger = button("More save options");
    const menu = page.getByRole("menu", {
      name: "More save options",
      exact: true,
    });
    assert(await trigger.isEnabled());
    await trigger.tap();
    await menu.waitFor();
    assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), [
      "Copy bank XML to clipboard",
      "Re-sign Bank",
    ]);
    for (const name of ["Copy bank XML to clipboard", "Re-sign Bank"]) {
      assert(
        await menu.getByRole("menuitem", { name, exact: true }).isEnabled(),
      );
    }
    const popup = await menu.boundingBox();
    const anchor = await trigger.boundingBox();
    const editor = await page.locator(".document-editor").boundingBox();
    assert(popup && anchor && editor);
    assert(
      popup.width > 0 &&
        popup.height > 0 &&
        popup.x >= -boundsTolerance &&
        popup.y >= -boundsTolerance,
    );
    assert(popup.x + popup.width <= viewport.width + boundsTolerance);
    assert(popup.y + popup.height <= viewport.height + boundsTolerance);
    assert(popup.y + popup.height <= anchor.y + boundsTolerance);
    const outside = {
      x: editor.x + outsideInset,
      y: anchor.y + anchor.height / 2,
    };
    assert(
      outside.x > 0 &&
        outside.x < viewport.width &&
        outside.y > 0 &&
        outside.y < viewport.height,
    );
    assert(
      await page.evaluate(({ x, y }) => {
        const target = document.elementFromPoint(x, y);
        return (
          target?.closest(".document-editor") &&
          !target.closest(
            'button, input, select, textarea, a, label, summary, [role="menu"], [contenteditable="true"]',
          )
        );
      }, outside),
      "Outside dismissal must tap a neutral editor surface",
    );
    await page.touchscreen.tap(outside.x, outside.y);
    await menu.waitFor({ state: "hidden" });
    assert.deepEqual(await state(), before);
    await tab("Raw View").tap();
    const draft = edited.replace(
      "</Bank>",
      "<!-- synthetic pending touch draft --></Bank>",
    );
    await raw.fill(draft);
    await page
      .getByText("Unapplied Raw View changes", { exact: true })
      .waitFor();
    const pending = await state();
    for (const name of ["Settings", "More…"]) {
      await button(name).tap();
      await button("Back to editor").tap();
      await raw.waitFor();
      assert.deepEqual(await state(), pending);
      assert.equal(await raw.textContent(), draft);
      assert(await button("Open Bank…").isDisabled());
      assert(await button("Undo").isDisabled());
    }
    await button("Discard draft").tap();
    await button("Undo").tap();
    await dirty.waitFor({ state: "hidden" });
    assert.equal(await raw.textContent(), initial);
    const pointers = await page.evaluate(() => window.fixtureTouch.pointers);
    assert(pointers.length > 0 && pointers.length < pointerLimit);
    assert(
      pointers.every(([pointer, trusted]) => pointer === "touch" && trusted),
    );
    assert.deepEqual(unexpected, []);
    console.log(
      `Chromium ${browser.version()} emulated web touch at 390×640: save popup/outside dismissal and Settings/More retained dirty bank and Raw draft without output. Desktop Tools and physical/native touch remain unqualified.`,
    );
  } finally {
    await context.close();
  }
}
