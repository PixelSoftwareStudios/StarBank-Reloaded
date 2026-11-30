import assert from "node:assert/strict";
import {
  clickGtkMainWindowPrimary,
  focusGtkMainWindow,
  moveGtkMainWindowPointer,
  pressGtkMainWindowShiftTab,
  pressGtkMainWindowTab,
  releaseGtkMainWindowPrimary,
} from "./linux-gtk-dialog.mjs";
import { startNativeFocusTrace } from "./linux-native-focus-trace.mjs";

const header = ".document-editor .editor-open-actions";
const tooltipSelector = '.editor-tooltip[role="tooltip"]';
const selectedTable = 'button[role="tab"][aria-selected="true"]';
const queueSelector = 'aside[aria-label="File open requests"]';
const tabLimit = 24;
const focusTraceSlot = "__starbankNativeTooltipFocusTrace";
const pointerAckSlot = "__starbankNativeTooltipPointerAck";
const tolerance = 1;
const revealHelp = "Reveal the open bank in the file manager";
const unavailableHelp = "Open in Folder is unavailable on this platform.";
const cases = [
  { name: "Tools", help: "Open bank and map tools" },
  { name: "Settings", help: "Open editor settings" },
  { name: "Open in Folder" },
];
// The same total cap also bounds opt-in mouse/pointer diagnostics across all cases.
const focusEventLimit = cases.length * tabLimit * 6 + 32;
// Motion and primary down/up for two Table anchors and header/outside moves per case.
const pointerEventLimit = cases.length * 16 + 16;

/** Actual keyboard/hover help without activating header actions or a file manager. */
export async function verifyHeaderTooltips({
  command,
  waitFor,
  controls,
  assertInputsUnchanged,
}) {
  const { evaluate, hasHistory } = controls;
  let window;
  let pointerAckStarted = false;
  let pointerAckRequested = false;
  let pointerFailure;
  let traceRequested = false;
  let traceUnavailable = false;
  const focusTrace = [];
  async function recordFocus(action) {
    if (!traceRequested || traceUnavailable) return;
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
  const pressTab = () => pressGtkMainWindowTab(window);
  async function startPointerAck() {
    pointerAckRequested = true;
    pointerAckStarted = await evaluate(
      `
      const [slot, limit] = arguments;
      if (Object.hasOwn(window, slot)) throw new Error('Pointer acknowledgement already exists.');
      const types = ['mousemove', 'mousedown', 'mouseup'];
      let sequence = 0, truncated = false, move, down, up;
      function observe(event) {
        if (!event.isTrusted) return;
        if (sequence >= limit) { truncated = true; return; }
        const button = event.target instanceof Element ? event.target.closest('button') : null;
        const item = {event, sequence:++sequence, x:event.clientX, y:event.clientY,
          button:event.button, buttons:event.buttons,
          name:(button?.getAttribute('aria-label') || button?.textContent.trim() || '').slice(0,64),
          modified:event.shiftKey || event.ctrlKey || event.altKey || event.metaKey};
        if (event.type === 'mousemove') move = item;
        else if (event.type === 'mousedown') down = item;
        else up = item;
      }
      const detail = (item) => item ? {
        sequence:item.sequence, x:item.x, y:item.y, button:item.button, buttons:item.buttons,
        name:item.name, modified:item.modified, defaultPrevented:item.event.defaultPrevented,
      } : null;
      window[slot] = {
        snapshot:() => ({sequence, truncated, move:detail(move), down:detail(down), up:detail(up)}),
        stop:() => {for (const type of types) document.removeEventListener(type, observe, true); delete window[slot];},
      };
      for (const type of types) document.addEventListener(type, observe, true);
      return true;`,
      pointerAckSlot,
      pointerEventLimit,
    );
    assert(pointerAckStarted);
  }
  async function readPointerAck() {
    const value = await evaluate(
      "return window[arguments[0]]?.snapshot() ?? null;",
      pointerAckSlot,
    );
    assert(
      value && !value.truncated,
      "Trusted pointer acknowledgement is unavailable or exhausted.",
    );
    return value;
  }
  async function admitDomPoint(point, expectedName) {
    const viewport = await evaluate(
      `
      const [point, name, header] = arguments;
      const hit = document.elementFromPoint(point.x, point.y);
      const button = hit?.closest('button');
      if (!button || button.disabled || !document.hasFocus() || document.visibilityState !== 'visible') return null;
      if ((button.getAttribute('aria-label') || button.textContent.trim()) !== name) return null;
      if (name === 'Table View') {
        if (button.getAttribute('role') !== 'tab' || button.getAttribute('aria-selected') !== 'true') return null;
      } else if (!button.closest(header)) return null;
      const bounds = button.getBoundingClientRect();
      if (point.x !== Math.floor((bounds.left+bounds.right)/2) || point.y !== Math.floor((bounds.top+bounds.bottom)/2)) return null;
      if (document.querySelector('dialog[open], [role="menu"], section[aria-label="Settings"]')) return null;
      return {width:innerWidth, height:innerHeight, devicePixelRatio,
        scale:visualViewport?.scale, offsetLeft:visualViewport?.offsetLeft, offsetTop:visualViewport?.offsetTop};`,
      point,
      expectedName,
      header,
    );
    assert(
      viewport,
      `Expected the unchanged unobstructed ${expectedName} center.`,
    );
    return viewport;
  }
  function atPoint(event, point, expectedName) {
    return (
      event?.x === point.x &&
      event.y === point.y &&
      event.name === expectedName &&
      !event.modified
    );
  }
  async function move(point, expectedName) {
    const viewport = await admitDomPoint(point, expectedName);
    const before = await readPointerAck();
    const { moved } = await moveGtkMainWindowPointer(window, viewport, point);
    if (moved)
      await waitFor(
        `trusted pointer coordinates over ${expectedName}`,
        async () => {
          const ack = await readPointerAck();
          return (
            ack.move?.sequence > before.sequence &&
            atPoint(ack.move, point, expectedName) &&
            ack.move.buttons === 0
          );
        },
      );
    // A no-distance move is admitted by the exact physical position receipt, not a new event.
    await admitDomPoint(point, expectedName);
  }
  async function clickTable() {
    const point = await waitFor(
      "the unchanged selected Table center",
      neutralPoint,
    );
    await move(point, "Table View");
    const viewport = await admitDomPoint(point, "Table View");
    const before = await readPointerAck();
    await clickGtkMainWindowPrimary(window, viewport, point);
    try {
      await waitFor(
        "complete trusted primary Table click and release",
        async () => {
          const ack = await readPointerAck();
          return (
            ack.down?.sequence > before.sequence &&
            ack.up?.sequence > ack.down.sequence &&
            atPoint(ack.down, point, "Table View") &&
            atPoint(ack.up, point, "Table View") &&
            ack.down.button === 0 &&
            ack.down.buttons === 1 &&
            ack.up.button === 0 &&
            ack.up.buttons === 0
          );
        },
      );
      await waitFor(
        "the Table trigger focused after the native click",
        tableFocused,
      );
      await admitDomPoint(point, "Table View");
    } catch (clickError) {
      try {
        await releaseGtkMainWindowPrimary(window);
      } catch (releaseError) {
        throw new AggregateError(
          [clickError, releaseError],
          "Table click acknowledgement and emergency release failed.",
        );
      }
      throw clickError;
    }
  }
  const state = async () => ({
    ...(await evaluate(
      `const text = (s) => document.querySelector(s)?.textContent.trim() ?? null;
      const field = document.querySelector('table input[aria-label="Gold value"]');
      return {name:text('.document-editor h1'), tab:text(arguments[0]),
        gold:field ? {value:field.value, readOnly:field.readOnly} : null,
        dirty:text('.editor-dirty-status'), draft:text('.editor-draft-actions'),
        queue:Array.from(document.querySelectorAll(arguments[1] + ' p[title]'),
          (item) => [item.title, item.textContent.trim()]),
        historyControls:Array.from(document.querySelectorAll('.document-editor button'))
          .filter((button) => ['Undo','Redo'].includes(button.textContent.trim()))
          .map((button) => [button.textContent.trim(), button.disabled, button.getAttribute('aria-disabled')]),
        overlays:document.querySelectorAll('dialog[open], [role="menu"], section[aria-label="Settings"]').length};`,
      selectedTable,
      queueSelector,
    )),
    history: await hasHistory(),
  });
  const readTarget = (name) =>
    evaluate(
      `
    const buttons = Array.from(document.querySelectorAll(arguments[0] + ' button'))
      .filter((button) => button.getAttribute('aria-label') === arguments[1]);
    if (buttons.length !== 1) return null;
    const button = buttons[0], bounds = button.getBoundingClientRect();
    const x = Math.floor((bounds.left + bounds.right)/2), y = Math.floor((bounds.top + bounds.bottom)/2);
    return {focused:document.activeElement === button, nativeDisabled:button.disabled,
      ariaDisabled:button.getAttribute('aria-disabled'), description:button.getAttribute('aria-description'),
      reachable:bounds.width > 0 && bounds.height > 0 && bounds.left >= 0 && bounds.right <= innerWidth &&
        bounds.top >= 0 && bounds.bottom <= innerHeight && button.contains(document.elementFromPoint(x,y)),
      point:{x,y}};`,
      header,
      name,
    );
  const readHelp = (name) =>
    evaluate(
      `
    const visible = (node) => {const r = node.getBoundingClientRect(), style = getComputedStyle(node);
      return r.width > 0 && r.height > 0 && style.display !== 'none' && style.visibility === 'visible' && Number(style.opacity) > 0;};
    const button = Array.from(document.querySelectorAll(arguments[0] + ' button'))
      .find((item) => item.getAttribute('aria-label') === arguments[1]);
    if (!button) return null;
    const tips = Array.from(document.querySelectorAll(arguments[2])).filter(visible);
    const linked = (button.getAttribute('aria-describedby') || '').split(/\\s+/).filter(Boolean)
      .map((id) => document.getElementById(id)).filter((node) => node && tips.includes(node));
    if (tips.length !== 1 || linked.length !== 1) return null;
    const tip = linked[0], bounds = tip.getBoundingClientRect(), trigger = button.getBoundingClientRect();
    return {id:tip.id, copy:tip.textContent.trim(), side:tip.getAttribute('data-side'),
      bounds:{left:bounds.left,right:bounds.right,top:bounds.top,bottom:bounds.bottom},
      trigger:{top:trigger.top,bottom:trigger.bottom},
      viewport:{width:document.documentElement.clientWidth,height:innerHeight},
      focused:document.activeElement === button};`,
      header,
      name,
      tooltipSelector,
    );
  const allDismissed = () =>
    evaluate(`return !document.querySelector(arguments[0]);`, tooltipSelector);
  const neutralPoint = () =>
    evaluate(
      `
    const tab = document.querySelector(arguments[0]);
    if (!tab || tab.textContent.trim() !== 'Table View') return null;
    const bounds = tab.getBoundingClientRect();
    const x = Math.floor((bounds.left + bounds.right)/2), y = Math.floor((bounds.top + bounds.bottom)/2);
    return bounds.width > 0 && bounds.height > 0 && x >= 0 && x < innerWidth && y >= 0 && y < innerHeight &&
      tab.contains(document.elementFromPoint(x,y)) ? {x,y} : null;`,
      selectedTable,
    );
  const tableFocused = () =>
    evaluate(
      `return document.activeElement === document.querySelector(arguments[0]);`,
      selectedTable,
    );
  function assertPlacement(help) {
    assert(
      help.id,
      "The visible tooltip must have an accessible description ID.",
    );
    assert(
      help.bounds.left >= -tolerance &&
        help.bounds.right <= help.viewport.width + tolerance,
    );
    assert(
      help.bounds.top >= -tolerance &&
        help.bounds.bottom <= help.viewport.height + tolerance,
    );
    assert(
      ["bottom", "top"].includes(help.side),
      "Header help must use its requested side or the collision-flipped side.",
    );
    if (help.side === "bottom")
      assert(help.bounds.top >= help.trigger.bottom - tolerance);
    else assert(help.bounds.bottom <= help.trigger.top + tolerance);
  }
  const before = await state();
  assert(before.name && before.gold && before.tab === "Table View");
  assert.equal(before.gold.readOnly, false);
  assert.equal(before.draft, null);
  assert.equal(before.overlays, 0);
  await assertInputsUnchanged();
  const errors = [];
  try {
    window = await focusGtkMainWindow();
    await startPointerAck();
    traceRequested = true;
    try {
      traceUnavailable =
        (await startNativeFocusTrace(evaluate, {
          slot: focusTraceSlot,
          selector: '[role="group"][aria-label="Bank file path"]',
          limit: focusEventLimit,
          pointerEvents: true,
        })) !== true;
    } catch {
      traceUnavailable = true;
    }
    for (const item of cases) {
      try {
        await clickTable();
      } finally {
        await recordFocus({ case: item.name, action: "Table View click" });
      }
      const outside = await waitFor(
        "an unobstructed selected Table tab",
        neutralPoint,
      );
      await recordFocus({
        case: item.name,
        action: "before neutral Table pointer move",
      });
      try {
        await move(outside, "Table View");
      } finally {
        await recordFocus({
          case: item.name,
          action: "after neutral Table pointer move",
        });
      }
      await waitFor("dismissed help before the next header case", allDismissed);
      const target = await waitFor(`${item.name} header target`, () =>
        readTarget(item.name),
      );
      assert(target.reachable && !target.nativeDisabled);
      const helpText =
        item.name === "Open in Folder"
          ? target.ariaDisabled === "true"
            ? unavailableHelp
            : revealHelp
          : item.help;
      if (item.name === "Open in Folder" && target.ariaDisabled === "true")
        assert.equal(target.description, unavailableHelp);
      else assert.notEqual(target.ariaDisabled, "true");
      for (
        let step = 0;
        !(await readTarget(item.name)).focused && step < tabLimit;
        step++
      ) {
        try {
          await pressGtkMainWindowShiftTab(window);
        } finally {
          await recordFocus({
            case: item.name,
            key: "Tab",
            shift: true,
            transport: "X11",
          });
        }
      }
      assert(
        (await readTarget(item.name)).focused,
        `Reverse Tab did not reach ${item.name}.`,
      );
      const keyboard = await waitFor(`${item.name} keyboard tooltip`, () =>
        readHelp(item.name),
      );
      assert.equal(keyboard.copy, helpText);
      assert(keyboard.focused);
      assertPlacement(keyboard);
      try {
        await pressTab();
      } finally {
        await recordFocus({
          case: item.name,
          key: "Tab",
          shift: false,
          transport: "X11",
        });
      }
      await waitFor(`${item.name} tooltip dismissal on native blur`, () =>
        evaluate(
          `
        const button = Array.from(document.querySelectorAll(arguments[0] + ' button'))
          .find((item) => item.getAttribute('aria-label') === arguments[1]);
        return button && document.activeElement !== button && !document.getElementById(arguments[2]) &&
          !(button.getAttribute('aria-describedby') || '').split(/\\s+/).includes(arguments[2]);`,
          header,
          item.name,
          keyboard.id,
        ),
      );
      await clickTable();
      await move(outside, "Table View");
      await waitFor(
        "closed help after returning to the Table tab",
        allDismissed,
      );
      assert(await tableFocused());
      await move((await readTarget(item.name)).point, item.name);
      const hovered = await waitFor(`${item.name} pointer tooltip`, () =>
        readHelp(item.name),
      );
      assert.equal(hovered.copy, helpText);
      assert(
        await tableFocused(),
        "Hover must not move keyboard focus or activate the action.",
      );
      assertPlacement(hovered);
      await move(outside, "Table View");
      await waitFor(
        `${item.name} tooltip dismissal on outside pointer move`,
        allDismissed,
      );
      assert(await tableFocused());
      assert.deepEqual(await state(), before);
      await assertInputsUnchanged();
      console.log(
        `Linux native tooltip: ${item.name} exact keyboard/hover help, viewport placement and blur/outside dismissal passed without activation.`,
      );
    }
  } catch (error) {
    errors.push(error);
    if (pointerAckRequested) {
      try {
        pointerFailure = await readPointerAck();
      } catch {
        pointerFailure = { unavailable: true };
      }
    }
    await recordFocus("failure_before_cleanup");
  } finally {
    for (const cleanup of [
      async () => {
        if (traceRequested)
          await evaluate("window[arguments[0]]?.stop();", focusTraceSlot);
      },
      () => command("/actions", "DELETE"),
      async () => {
        await clickTable();
        await move(
          await waitFor("the cleanup Table tab target", neutralPoint),
          "Table View",
        );
        await waitFor(
          "all header help dismissed after verification",
          allDismissed,
        );
      },
      async () => {
        assert.deepEqual(await state(), before);
        await assertInputsUnchanged();
      },
      async () => {
        if (pointerAckRequested)
          await evaluate("window[arguments[0]]?.stop();", pointerAckSlot);
      },
      () => command("/actions", "DELETE"),
    ]) {
      try {
        await cleanup();
      } catch (error) {
        errors.push(error);
      }
    }
  }
  if (errors.length) {
    console.error(
      "Native tooltip pointer acknowledgement:",
      JSON.stringify(pointerFailure),
    );
    console.error(
      "Native tooltip focus trace:",
      JSON.stringify({ unavailable: traceUnavailable, steps: focusTrace }),
    );
    throw new AggregateError(
      errors,
      "Header tooltip verification or cleanup failed.",
    );
  }
}
