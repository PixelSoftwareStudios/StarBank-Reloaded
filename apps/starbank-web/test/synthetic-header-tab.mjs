import assert from "node:assert/strict";

// Unit coverage using untrusted DOM keys; actual keyboard suites stay separate.
export function dispatchSyntheticHeaderTab(tab, options = {}) {
  return tab.evaluate((target, options) => {
    const { cancelBeforeDispatch, ...overrides } = options;
    const tabKeyCode = 9;
    const event = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      key: "Unidentified",
      code: "Tab",
      keyCode: tabKeyCode,
      which: tabKeyCode,
      shiftKey: true,
      ...overrides,
    });
    if (cancelBeforeDispatch) event.preventDefault();
    target.dispatchEvent(event);
    return { trusted: event.isTrusted, prevented: event.defaultPrevented };
  }, options);
}

export async function verifySyntheticHeaderTab(page, tab) {
  const picker = page.locator(".document-editor header .profile-picker");
  const summary = picker.locator(":scope > summary");
  const author = picker.getByLabel("Map author handle supplied by you");
  const load = picker.getByRole("button", {
    name: "Load Profile…",
    exact: true,
  });
  const focused = page.locator(":focus");
  let chooserCount = 0;
  const onChooser = () => chooserCount++;
  page.on("filechooser", onChooser);
  try {
    assert.equal(await picker.getAttribute("open"), null);
    await tab.click();
    assert.deepEqual(await dispatchSyntheticHeaderTab(tab), {
      trusted: false,
      prevented: true,
    });
    await summary.and(focused).waitFor();
    assert.equal(await picker.getAttribute("open"), null);

    // A synthetic event aimed at an inactive trigger must not move header focus.
    assert.deepEqual(await dispatchSyntheticHeaderTab(tab), {
      trusted: false,
      prevented: false,
    });
    assert.equal(await summary.and(focused).count(), 1);

    for (const options of [
      { ctrlKey: true },
      { altKey: true },
      { metaKey: true },
      { isComposing: true },
      { key: "Tab" },
      { code: "ArrowRight" },
      { shiftKey: false },
      { cancelBeforeDispatch: true },
    ]) {
      await tab.click();
      assert.deepEqual(await dispatchSyntheticHeaderTab(tab, options), {
        trusted: false,
        prevented: options.cancelBeforeDispatch === true,
      });
      assert.equal(await tab.and(focused).count(), 1);
    }

    await summary.click();
    await author.waitFor();
    assert.equal(await load.isDisabled(), true);
    assert.equal(
      await picker.getByLabel("Bank profile file").isVisible(),
      false,
    );
    await tab.click();
    assert.deepEqual(await dispatchSyntheticHeaderTab(tab), {
      trusted: false,
      prevented: true,
    });
    await author.and(focused).waitFor();

    await author.fill("9-S2-1-123");
    await load.and(page.locator(":enabled")).waitFor();
    await tab.click();
    assert.deepEqual(await dispatchSyntheticHeaderTab(tab), {
      trusted: false,
      prevented: true,
    });
    await load.and(focused).waitFor();
    assert.equal(chooserCount, 0);
    assert.equal(await tab.getAttribute("aria-selected"), "true");
    await author.fill("");
    await summary.click();
    assert.equal(await picker.getAttribute("open"), null);
    await tab.click();
  } finally {
    page.off("filechooser", onChooser);
  }
  console.log(
    "Synthetic Unidentified Tab header unit cases passed (untrusted DOM events).",
  );
}
