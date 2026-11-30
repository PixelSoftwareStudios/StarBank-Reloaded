import assert from "node:assert/strict";

function windowId(value, allowRoot = false) {
  assert.equal(typeof value, "string");
  assert.match(value, allowRoot ? /^(0|[1-9]\d*)$/ : /^[1-9]\d*$/);
  assert(Number.isSafeInteger(Number(value)));
  return value;
}

function shellFields(text, expected) {
  assert.equal(typeof text, "string");
  const lines = text.trimEnd().split("\n");
  assert.equal(lines.length, expected.length);
  const fields = {};
  for (const line of lines) {
    const match = /^([A-Z]+)=(-?\d+)$/.exec(line);
    assert(match && expected.includes(match[1]));
    const [, key, value] = match;
    assert(!Object.hasOwn(fields, key), `Duplicate X11 field ${key}.`);
    assert(Number.isSafeInteger(Number(value)), `Unsafe X11 field ${key}.`);
    fields[key] = value;
  }
  assert(expected.every((key) => Object.hasOwn(fields, key)));
  return fields;
}

export function parseX11Geometry(text, expectedWindow) {
  windowId(expectedWindow);
  const fields = shellFields(text, [
    "WINDOW",
    "X",
    "Y",
    "WIDTH",
    "HEIGHT",
    "SCREEN",
  ]);
  assert.equal(windowId(fields.WINDOW), expectedWindow);
  const result = {
    window: fields.WINDOW,
    x: Number(fields.X),
    y: Number(fields.Y),
    width: Number(fields.WIDTH),
    height: Number(fields.HEIGHT),
    screen: Number(fields.SCREEN),
  };
  assert(result.width > 0 && result.height > 0 && result.screen >= 0);
  return result;
}

export function parseX11Pointer(text) {
  const fields = shellFields(text, ["X", "Y", "SCREEN", "WINDOW"]);
  const result = {
    window: windowId(fields.WINDOW, true),
    x: Number(fields.X),
    y: Number(fields.Y),
    screen: Number(fields.SCREEN),
  };
  assert(result.x >= 0 && result.y >= 0 && result.screen >= 0);
  return result;
}

/** Accept only the measured unscaled, undecorated Xvfb viewport contract. */
export function nativePointerPoint(viewport, geometry, point) {
  windowId(geometry.window);
  for (const value of [
    geometry.x,
    geometry.y,
    geometry.width,
    geometry.height,
    geometry.screen,
    viewport.width,
    viewport.height,
    point.x,
    point.y,
  ])
    assert(Number.isSafeInteger(value));
  assert(geometry.width > 0 && geometry.height > 0 && geometry.screen >= 0);
  assert(viewport.width > 0 && viewport.height > 0);
  assert.equal(
    viewport.devicePixelRatio,
    1,
    "Native pointer proof requires scale one.",
  );
  assert.equal(viewport.scale, 1);
  assert.equal(viewport.offsetLeft, 0);
  assert.equal(viewport.offsetTop, 0);
  assert.equal(
    viewport.width,
    geometry.width,
    "CSS and X11 client widths must agree.",
  );
  assert.equal(
    viewport.height,
    geometry.height,
    "CSS and X11 client heights must agree.",
  );
  assert(
    point.x >= 0 &&
      point.x < viewport.width &&
      point.y >= 0 &&
      point.y < viewport.height,
  );
  const rootX = geometry.x + point.x,
    rootY = geometry.y + point.y;
  assert(
    Number.isSafeInteger(rootX) &&
      Number.isSafeInteger(rootY) &&
      rootX >= 0 &&
      rootY >= 0,
  );
  return { x: point.x, y: point.y, rootX, rootY, screen: geometry.screen };
}
