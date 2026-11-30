// Bounded, passive trusted-input diagnostics shared by the native UI verifiers.
export function startNativeFocusTrace(
  evaluate,
  { slot, selector, limit, pointerEvents = false },
) {
  return evaluate(
    `
    const [slot, selector, limit, pointerEvents] = arguments;
    const types = ["keydown", "keyup", "focusin", "focusout"];
    if (pointerEvents)
      types.push("pointerdown", "pointerup", "pointermove", "mousedown", "mouseup", "mousemove");
    const clip = (value) => value?.slice(0, 64) ?? null;
    function describe(element) {
      if (!(element instanceof Element)) return null;
      return {
        tag: element.localName,
        role: clip(element.getAttribute("role")),
        label: clip(element.getAttribute("aria-label")),
        tabIndex: element.tabIndex ?? null,
        disabled: element instanceof HTMLButtonElement ? element.disabled : null,
        ariaDisabled: clip(element.getAttribute("aria-disabled")),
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
      } else if (event instanceof MouseEvent) {
        Object.assign(detail, {
          button: event.button, buttons: event.buttons,
          shift: event.shiftKey, ctrl: event.ctrlKey, alt: event.altKey, meta: event.metaKey,
        });
        if (typeof PointerEvent !== "undefined" && event instanceof PointerEvent)
          Object.assign(detail, {pointerType: clip(event.pointerType), primary: event.isPrimary});
      } else {
        detail.relatedTarget = describe(event.relatedTarget);
      }
      pending.push({ event, detail });
    }
    function snapshot() {
      const group = document.querySelector(selector);
      const style = group ? getComputedStyle(group) : null;
      const views = document.querySelector('[role="tablist"][aria-label="Bank views"]');
      const tabs = pointerEvents && views ? Array.from(views.querySelectorAll('button[role="tab"]')).slice(0, 3) : [];
      const table = tabs.find((tab) => tab.textContent.trim() === "Table View");
      return {
        viewTabList: views ? {tabIndex: views.tabIndex,
          containsFocus: views.contains(document.activeElement)} : null,
        activeElement: describe(document.activeElement),
        documentFocused: document.hasFocus(),
        ...(pointerEvents ? {
          documentVisibility: document.visibilityState,
          tableActive: table ? table.matches(":active") : null,
          viewTabs: tabs.map((tab) => ({...describe(tab), selected: clip(tab.getAttribute("aria-selected"))})),
        } : {}),
        headerTargets: Array.from(document.querySelectorAll('.document-editor .editor-open-actions button'))
          .slice(0, 8).map(describe),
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
    slot,
    selector,
    limit,
    pointerEvents,
  );
}
