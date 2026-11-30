import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  focusGtkMainWindow,
  pressGtkMainWindowShiftTab,
} from "./linux-gtk-dialog.mjs";

const run = promisify(execFile);
const title = "StarBank Reloaded";
const pathSelector = '[role="group"][aria-label="Bank file path"]';
const queueSelector = 'aside[aria-label="File open requests"]';
const narrow = { width: 540, height: 500 };
const wide = { width: 1100, height: 700 };
const commandTimeout = 3_000;
const outputLimit = 4_096;
const tolerance = 1;
const tabLimit = 24;
const focusTraceSlot = "__starbankNativeLayoutFocusTrace";
// Four key events and normally two focus events per reverse-Tab chord.
const focusEventLimit = tabLimit * 6 + 32;
const homeKey = "\uE011";
const endKey = "\uE010";
const rightKey = "\uE014";
// Leave room beyond one ArrowRight step so the manual position is not the tail.
const minimumManualOverflow = 49;

async function xdotool(args) {
  const { stdout } = await run("xdotool", args, {
    encoding: "utf8",
    killSignal: "SIGKILL",
    timeout: commandTimeout,
    maxBuffer: outputLimit,
  });
  return stdout.trim();
}

async function geometry(window) {
  assert.equal(await xdotool(["getwindowname", window]), title);
  const output = await xdotool(["getwindowgeometry", "--shell", window]);
  const entries = output.split("\n").map((line) => {
    assert.match(line, /^(WINDOW|X|Y|WIDTH|HEIGHT|SCREEN)=-?\d+$/);
    const [key, value] = line.split("=");
    return [key, Number(value)];
  });
  const values = new Map(entries);
  assert.equal(entries.length, 6);
  assert.equal(values.size, 6);
  assert.equal(values.get("WINDOW"), Number(window));
  const size = { width: values.get("WIDTH"), height: values.get("HEIGHT") };
  for (const value of Object.values(size))
    assert(Number.isSafeInteger(value) && value > 0);
  return size;
}

function startFocusTrace(evaluate) {
  return evaluate(
    `
    const [slot, selector, limit] = arguments;
    const types = ["keydown", "keyup", "focusin", "focusout"];
    const clip = (value) => value?.slice(0, 64) ?? null;
    function describe(element) {
      if (!(element instanceof Element)) return null;
      return {
        tag: element.localName,
        role: clip(element.getAttribute("role")),
        label: clip(element.getAttribute("aria-label")),
        tabIndex: element.tabIndex ?? null,
        tableTab: element.matches('button[role="tab"]') &&
          element.textContent.trim() === "Table View",
        breadcrumb: element.matches(selector),
      };
    }
    const pending = [];
    let captured = 0;
    let truncated = false;
    function observe(event) {
      if (!event.isTrusted) return;
      if (captured >= limit) {
        truncated = true;
        return;
      }
      captured++;
      const detail = { type: event.type, trusted: true, target: describe(event.target) };
      if (event instanceof KeyboardEvent) {
        Object.assign(detail, {
          key: clip(event.key), code: clip(event.code),
          // Legacy values are diagnostic only, for comparison with React key normalization.
          legacyKeyCode: event.keyCode, legacyWhich: event.which,
          shift: event.shiftKey, ctrl: event.ctrlKey, alt: event.altKey, meta: event.metaKey,
          repeat: event.repeat, composing: event.isComposing,
        });
      } else {
        detail.relatedTarget = describe(event.relatedTarget);
      }
      pending.push({ event, detail });
    }
    function snapshot() {
      const group = document.querySelector(selector);
      const style = group ? getComputedStyle(group) : null;
      const views = document.querySelector('[role="tablist"][aria-label="Bank views"]');
      return {
        viewTabList: views ? {tabIndex: views.tabIndex,
          containsFocus: views.contains(document.activeElement)} : null,
        activeElement: describe(document.activeElement),
        documentFocused: document.hasFocus(),
        breadcrumb: group ? {
          tabIndex: group.tabIndex, explicitTabIndex: clip(group.getAttribute("tabindex")),
          connected: group.isConnected, hasClientRect: group.getClientRects().length > 0,
          display: style.display, visibility: style.visibility,
          contentVisibility: style.contentVisibility,
          hiddenAncestor: group.closest("[hidden]") !== null,
          inertAncestor: group.closest("[inert]") !== null,
          ariaHiddenAncestor: group.closest('[aria-hidden="true"]') !== null,
        } : null,
        // The WebDriver snapshot runs after event dispatch, including later handlers.
        events: pending.splice(0).map(({ event, detail }) =>
          ({ ...detail, defaultPrevented: event.defaultPrevented })),
        truncated,
      };
    }
    window[slot] = {
      snapshot,
      stop() {
        for (const type of types) document.removeEventListener(type, observe, true);
        delete window[slot];
      },
    };
    for (const type of types) document.addEventListener(type, observe, true);
    return true;`,
    focusTraceSlot,
    pathSelector,
    focusEventLimit,
  );
}

/** Geometry/keyboard proof on the owned synthetic X11 window, without file actions. */
export async function verifyNativeLayout({
  command,
  waitFor,
  controls,
  expectedPath,
  assertInputsUnchanged,
}) {
  const { evaluate, clickTab, hasHistory } = controls;
  const window = await focusGtkMainWindow();
  assert.match(window, /^[1-9]\d*$/);
  const original = await geometry(window);
  assert(expectedPath.startsWith("/"));
  const expectedSegments = ["/", ...expectedPath.split("/").filter(Boolean)];
  let traceRequested = false;
  let traceUnavailable = false;
  const focusTrace = [];
  async function recordFocus(action) {
    if (traceUnavailable) return;
    try {
      const snapshot = await evaluate(
        "return window[arguments[0]]?.snapshot() ?? null;",
        focusTraceSlot,
      );
      if (snapshot) focusTrace.push({ action, ...snapshot });
      else traceUnavailable = true;
    } catch {
      traceUnavailable = true;
    }
  }
  async function press(key) {
    try {
      await command("/actions", "POST", {
        actions: [
          {
            type: "key",
            id: "native-layout-keyboard",
            actions: [
              { type: "keyDown", value: key },
              { type: "keyUp", value: key },
            ],
          },
        ],
      });
    } finally {
      await recordFocus({
        key: `U+${key.charCodeAt(0).toString(16).toUpperCase()}`,
        shift: false,
      });
    }
  }
  const editorState = async () => ({
    ...(await evaluate(
      `const text = (s) => document.querySelector(s)?.textContent.trim() ?? null;
      const field = document.querySelector('table input[aria-label="Gold value"]');
      return { name:text('.document-editor h1'), tab:text('[role="tab"][aria-selected="true"]'),
        gold:field ? {value:field.value, readOnly:field.readOnly} : null,
        dirty:text('.editor-dirty-status'), draft:text('.editor-draft-actions'),
        historyControls:Array.from(document.querySelectorAll('.document-editor button'))
          .filter((button) => ['Undo', 'Redo'].includes(button.textContent.trim()))
          .map((button) => [button.textContent.trim(), button.disabled, button.getAttribute('aria-disabled')]),
        queue:Array.from(document.querySelectorAll(arguments[0] + ' p[title]'),
          (item) => [item.title, item.textContent.trim()]),
        dialogs:document.querySelectorAll('dialog[open], [role="menu"]').length };`,
      queueSelector,
    )),
    history: await hasHistory(),
  });
  const readLayout = () =>
    evaluate(
      `
    const paths = document.querySelectorAll(arguments[0]);
    if (paths.length !== 1) return null;
    const edgeTolerance = arguments[1];
    const path = paths[0], sidebar = document.querySelector('aside.map-pane');
    const workspace = document.querySelector('.bank-workspace');
    const filename = path.querySelector('[aria-current="location"]');
    if (!sidebar || !workspace || !filename) return null;
    const bounds = path.getBoundingClientRect(), name = filename.getBoundingClientRect();
    const rect = (node) => { const r = node.getBoundingClientRect();
      return {left:r.left, right:r.right, top:r.top, bottom:r.bottom}; };
    return { viewport:{width:innerWidth, height:innerHeight},
      clientWidth:document.documentElement.clientWidth,
      pageWidth:Math.max(document.documentElement.scrollWidth, document.body.scrollWidth),
      segments:Array.from(path.querySelectorAll('li bdi'), (item) => item.textContent),
      offset:path.scrollLeft, limit:path.scrollWidth - path.clientWidth,
      visible:bounds.width > 0 && bounds.height > 0,
      filenameVisible:name.left >= bounds.left - edgeTolerance && name.right <= bounds.right + edgeTolerance,
      focused:document.activeElement === path,
      focusVisible:path.matches(':focus-visible') && getComputedStyle(path).outlineStyle === 'solid',
      scrollbarHidden:getComputedStyle(path).scrollbarWidth === 'none' ||
        getComputedStyle(path, '::-webkit-scrollbar').display === 'none',
      sidebar:rect(sidebar), workspace:rect(workspace), quickOptions:rect(sidebar.querySelector('.map-options')),
      sidebarBottomInset:parseFloat(getComputedStyle(sidebar).paddingBottom) + parseFloat(getComputedStyle(sidebar).borderBottomWidth),
      actions:Array.from(document.querySelectorAll('.document-editor .editor-open-actions button'), (button) => {
        const r = button.getBoundingClientRect();
        const hit = document.elementFromPoint((r.left+r.right)/2, (r.top+r.bottom)/2);
        return {name:button.getAttribute('aria-label') || button.textContent.trim(), width:r.width, height:r.height,
          reachable:r.width > 0 && r.height > 0 && r.left >= 0 && r.right <= innerWidth &&
            r.top >= 0 && r.bottom <= innerHeight && button.contains(hit)};
      }) };`,
      pathSelector,
      tolerance,
    );
  const before = await editorState();
  assert.equal(before.name, expectedSegments.at(-1));
  assert.equal(before.tab, "Table View");
  assert.equal(before.gold?.readOnly, false);
  assert(before.dirty && before.history && before.queue.length > 0);
  assert.equal(before.draft, null);
  assert.equal(before.dialogs, 0);
  await assertInputsUnchanged();
  const initial = await waitFor("the native breadcrumb layout", readLayout);
  function assertLayout(layout, stacked) {
    assert.deepEqual(layout.segments, expectedSegments);
    assert(layout.visible && layout.scrollbarHidden);
    assert(
      layout.pageWidth <= layout.clientWidth + tolerance,
      `Horizontal page overflow: ${layout.pageWidth}px content / ${layout.clientWidth}px viewport.`,
    );
    assert.deepEqual(
      layout.actions.map((item) => item.name),
      ["Open Bank…", "Open in Folder", "Tools", "Settings"],
    );
    for (const [index, action] of layout.actions.entries()) {
      assert(
        action.reachable,
        `${action.name} must remain an unobstructed pointer target.`,
      );
      assert(
        Math.abs(action.width - initial.actions[index].width) <= tolerance,
      );
      assert(
        Math.abs(action.height - initial.actions[index].height) <= tolerance,
      );
    }
    if (stacked)
      assert(
        layout.sidebar.top >= layout.workspace.bottom - tolerance,
        "The narrow native shell must place the map sidebar below the workspace.",
      );
    else {
      assert(layout.sidebar.right <= layout.workspace.left + tolerance);
      assert(layout.quickOptions.bottom <= layout.viewport.height + tolerance);
      assert(layout.quickOptions.top >= 0);
      assert(
        Math.abs(layout.sidebar.bottom - layout.viewport.height) <= tolerance,
        "The wide sidebar must reach the viewport bottom.",
      );
      assert(
        Math.abs(
          layout.quickOptions.bottom -
            (layout.sidebar.bottom - layout.sidebarBottomInset),
        ) <= tolerance,
        "Quick Options must stay pinned to the sidebar bottom.",
      );
    }
  }
  async function resize(size) {
    const previous = await geometry(window);
    if (previous.width !== size.width || previous.height !== size.height)
      await xdotool([
        "windowsize",
        "--sync",
        window,
        String(size.width),
        String(size.height),
      ]);
    await waitFor(
      `native X11 geometry ${size.width}×${size.height}`,
      async () => {
        const actual = await geometry(window);
        return actual.width === size.width && actual.height === size.height;
      },
    );
  }
  const atTail = (layout) =>
    layout?.filenameVisible &&
    Math.abs(layout.limit - layout.offset) <= tolerance;
  const errors = [];
  try {
    assertLayout(initial, false);
    assert(
      initial.limit > minimumManualOverflow,
      `The fixture path must overflow enough for manual scrolling; observed ${initial.limit}px.`,
    );
    await waitFor("the initial complete filename at the tail", async () =>
      atTail(await readLayout()),
    );
    traceRequested = true;
    try {
      traceUnavailable = (await startFocusTrace(evaluate)) !== true;
    } catch {
      traceUnavailable = true;
    }
    try {
      await clickTab("Table View");
    } finally {
      await recordFocus("Table View click");
    }
    for (
      let step = 0;
      !(await readLayout()).focused && step < tabLimit;
      step++
    ) {
      try {
        await pressGtkMainWindowShiftTab(window);
      } finally {
        await recordFocus({ key: "Tab", shift: true, transport: "X11" });
      }
    }
    assert(
      (await readLayout()).focused,
      "Reverse Tab did not reach the breadcrumb scroll group.",
    );
    await press(homeKey);
    await waitFor("breadcrumb Home and visible keyboard focus", async () => {
      const layout = await readLayout();
      return layout.focused && layout.focusVisible && layout.offset === 0;
    });
    await press(rightKey);
    const manual = await waitFor(
      "manual breadcrumb keyboard scroll",
      async () => {
        const layout = await readLayout();
        return layout.offset > 0 && layout.offset < layout.limit - tolerance
          ? layout
          : null;
      },
    );
    await resize(narrow);
    const small = await waitFor(
      "the narrow viewport and retained manual scroll",
      async () => {
        const layout = await readLayout();
        return layout.viewport.width < initial.viewport.width &&
          layout.viewport.width <= narrow.width &&
          Math.abs(layout.offset - manual.offset) <= tolerance
          ? layout
          : null;
      },
    );
    assertLayout(small, true);
    await press(endKey);
    await waitFor("the narrow complete filename after End", async () => {
      const layout = await readLayout();
      return (
        atTail(layout) &&
        layout.limit > 0 &&
        layout.focused &&
        layout.focusVisible
      );
    });
    await resize(wide);
    const large = await waitFor(
      "the wide viewport and breadcrumb tail",
      async () => {
        const layout = await readLayout();
        return layout.viewport.width > initial.viewport.width && atTail(layout)
          ? layout
          : null;
      },
    );
    assertLayout(large, false);
    assert.deepEqual(await editorState(), before);
    await assertInputsUnchanged();
  } catch (error) {
    errors.push(error);
  } finally {
    for (const cleanup of [
      async () => {
        if (traceRequested)
          await evaluate("window[arguments[0]]?.stop();", focusTraceSlot);
      },
      () => command("/actions", "DELETE"),
      () => resize(original),
      async () => {
        const restored = await waitFor(
          "the restored viewport and breadcrumb tail",
          async () => {
            const layout = await readLayout();
            return layout.viewport.width === initial.viewport.width &&
              layout.viewport.height === initial.viewport.height &&
              atTail(layout)
              ? layout
              : null;
          },
        );
        assertLayout(restored, false);
        await clickTab("Table View");
        assert.deepEqual(await editorState(), before);
        await assertInputsUnchanged();
      },
    ]) {
      try {
        await cleanup();
      } catch (error) {
        errors.push(error);
      }
    }
  }
  if (errors.length) {
    if (traceRequested)
      console.error(
        "Native layout focus trace:",
        JSON.stringify({ unavailable: traceUnavailable, steps: focusTrace }),
      );
    throw new AggregateError(
      errors,
      "Native layout verification or restoration failed.",
    );
  }
  console.log(
    "Linux native layout: 540px stacked/1100px wide, breadcrumb keyboard scroll/tail, fixed action targets and restored geometry; dirty edit, history, queue and source bytes retained.",
  );
}
