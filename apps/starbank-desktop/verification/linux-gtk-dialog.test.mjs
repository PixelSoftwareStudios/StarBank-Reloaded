import assert from "node:assert/strict";
import { test } from "node:test";
import {
  waitForVisibleWindow,
  waitForWindowGone,
} from "./linux-gtk-dialog.mjs";
import {
  nativePointerPoint,
  parseX11Geometry,
  parseX11Pointer,
} from "./linux-native-coordinates.mjs";

const title = "StarBank Reloaded";
const args = ["search", "--name", "^StarBank Reloaded$"];
const badWindowStderr =
  "X Error of failed request:  BadWindow (invalid Window parameter)\n" +
  "  Major opcode of failed request:  20 (X_GetProperty)\n" +
  "  Resource id in failed request:  0x200003\n" +
  "  Serial number of failed request:  21\n" +
  "  Current serial number in output stream:  21\n";
const badTreeStderr =
  "X Error of failed request:  BadWindow (invalid Window parameter)\n" +
  "  Major opcode of failed request:  15 (X_QueryTree)\n" +
  "  Resource id in failed request:  0x200001\n" +
  "  Serial number of failed request:  24\n" +
  "  Current serial number in output stream:  24\n";

const badAttributesStderr =
  "X Error of failed request:  BadWindow (invalid Window parameter)\n" +
  "  Major opcode of failed request:  3 (X_GetWindowAttributes)\n" +
  "  Resource id in failed request:  0x20017a\n" +
  "  Serial number of failed request:  40\n" +
  "  Current serial number in output stream:  41\n";

function searchExit(stderr = "", overrides = {}) {
  return Object.assign(new Error("xdotool exited"), {
    cmd: ["xdotool", ...args].join(" "),
    code: 1,
    killed: false,
    signal: null,
    stdout: "",
    stderr,
    ...overrides,
  });
}

function virtualTime(search) {
  let elapsed = 0;
  const paused = [];
  function advance(milliseconds) {
    elapsed += milliseconds;
  }
  return {
    options: {
      now: () => elapsed,
      pause: async (milliseconds) => {
        paused.push(milliseconds);
        advance(milliseconds);
      },
      search: async (searchArgs, timeout) =>
        search(searchArgs, timeout, advance),
    },
    paused,
  };
}

for (const [query, stderr] of [
  ["attributes", badAttributesStderr],
  ["title", badWindowStderr],
  ["tree", badTreeStderr],
]) {
  test(`a ${query}-search BadWindow needs a later clean no-match result`, async () => {
    let attempts = 0;
    const outcomes = [searchExit(stderr), "2097155", searchExit()];
    const clock = virtualTime((searchArgs) => {
      assert.deepEqual(searchArgs, args);
      const outcome = outcomes[attempts++];
      if (outcome instanceof Error) throw outcome;
      return outcome;
    });
    await waitForWindowGone(title, clock.options);
    assert.equal(attempts, 3);
    assert.deepEqual(clock.paused, [100, 100]);
  });
}

test("a clean no-match result is immediate and preserves visible exact-title search", async () => {
  let attempts = 0;
  const clock = virtualTime((searchArgs) => {
    attempts += 1;
    assert.deepEqual(searchArgs, [
      "search",
      "--onlyvisible",
      "--name",
      "^Close\\?$",
    ]);
    throw searchExit("", {
      cmd: "xdotool search --onlyvisible --name ^Close\\?$",
    });
  });
  await waitForWindowGone("Close?", { ...clock.options, visibleOnly: true });
  assert.equal(attempts, 1);
  assert.deepEqual(clock.paused, []);
});

test("repeated BadWindow results stop within the original deadline", async () => {
  for (const stderr of [badWindowStderr, badTreeStderr, badAttributesStderr]) {
    const timeouts = [];
    const clock = virtualTime((searchArgs, timeout, advance) => {
      assert.deepEqual(searchArgs, args);
      timeouts.push(timeout);
      advance(timeout + (timeouts.length === 1 ? 0.5 : 0));
      throw searchExit(stderr);
    });
    await assert.rejects(waitForWindowGone(title, clock.options), {
      message: `The ${title} window did not close.`,
    });
    assert.deepEqual(timeouts, [3_000, 3_000, 3_000, 699]);
    assert.deepEqual(clock.paused, [100, 100, 100]);
    assert.equal(clock.options.now(), 9_999.5);
  }
});

test("a clean no-match at or after the deadline does not confirm closure", async () => {
  for (const elapsed of [10_000, 10_001]) {
    let attempts = 0;
    const clock = virtualTime((_searchArgs, _timeout, advance) => {
      attempts += 1;
      advance(elapsed);
      throw searchExit();
    });
    await assert.rejects(waitForWindowGone(title, clock.options), {
      message: `The ${title} window did not close.`,
    });
    assert.equal(attempts, 1);
    assert.deepEqual(clock.paused, []);
  }
});

test("unrelated commands, errors and incomplete results remain fatal", async () => {
  const failures = [
    searchExit(badAttributesStderr, { cmd: "xdotool getwindowname 2097155" }),
    searchExit(
      badAttributesStderr.replace(
        "3 (X_GetWindowAttributes)",
        "3 (X_QueryTree)",
      ),
    ),
    searchExit(
      badAttributesStderr.replace(
        "3 (X_GetWindowAttributes)",
        "4 (X_GetWindowAttributes)",
      ),
    ),
    searchExit(badWindowStderr, { cmd: "xdotool getwindowname 2097155" }),
    searchExit(badTreeStderr, { cmd: "xdotool getwindowname 2097155" }),
    searchExit(badWindowStderr, { code: 2 }),
    searchExit(badWindowStderr, { killed: true, signal: "SIGKILL" }),
    searchExit("", { killed: true, signal: "SIGKILL" }),
    searchExit(badWindowStderr, { stdout: "2097155\n" }),
    searchExit(badWindowStderr.replace("BadWindow", "BadMatch")),
    searchExit(
      badWindowStderr.replace("20 (X_GetProperty)", "15 (X_GetProperty)"),
    ),
    searchExit(badTreeStderr.replace("15 (X_QueryTree)", "20 (X_QueryTree)")),
    searchExit(badTreeStderr.replace("15 (X_QueryTree)", "16 (X_InternAtom)")),
    searchExit(badWindowStderr.replace("0x200003", "invalid")),
    searchExit(`${badWindowStderr}unexpected stderr\n`),
    searchExit("unterminated diagnostic"),
    searchExit(undefined, { stderr: undefined }),
  ];
  for (const failure of failures) {
    let attempts = 0;
    const clock = virtualTime(() => {
      attempts += 1;
      throw failure;
    });
    await assert.rejects(
      waitForWindowGone(title, clock.options),
      (error) => error === failure,
    );
    assert.equal(attempts, 1);
    assert.deepEqual(clock.paused, []);
  }
});

const visibleArgs = [
  "search",
  "--onlyvisible",
  "--name",
  "^StarBank Reloaded$",
];
const visibleCommand = ["xdotool", ...visibleArgs].join(" ");
const visibleExit = (stderr = "", overrides = {}) =>
  searchExit(stderr, { cmd: visibleCommand, ...overrides });

test("opening retries clean no-match and each exact search BadWindow before a unique result", async () => {
  const outcomes = [
    visibleExit(),
    visibleExit(badAttributesStderr),
    visibleExit(badTreeStderr),
    visibleExit(badWindowStderr),
    "2097155",
  ];
  let attempts = 0;
  const clock = virtualTime((searchArgs, timeout) => {
    assert.deepEqual(searchArgs, visibleArgs);
    assert.equal(timeout, 3_000);
    const outcome = outcomes[attempts++];
    if (outcome instanceof Error) throw outcome;
    return outcome;
  });
  assert.equal(await waitForVisibleWindow(title, clock.options), "2097155");
  assert.equal(attempts, 5);
  assert.deepEqual(clock.paused, [100, 100, 100, 100]);
});

test("opening escapes the exact title and accepts only one canonical uint32 ID", async () => {
  const clock = virtualTime((searchArgs) => {
    assert.deepEqual(searchArgs, [
      "search",
      "--onlyvisible",
      "--name",
      "^Close\\?$",
    ]);
    return "4294967295";
  });
  assert.equal(
    await waitForVisibleWindow("Close?", clock.options),
    "4294967295",
  );
  for (const invalid of [
    "2097155\n2097156",
    "",
    "0",
    "01",
    "-1",
    "+1",
    "4294967296",
    "2097155 ",
    undefined,
  ]) {
    let attempts = 0;
    const invalidClock = virtualTime(() => {
      attempts += 1;
      return invalid;
    });
    await assert.rejects(waitForVisibleWindow(title, invalidClock.options));
    assert.equal(attempts, 1);
    assert.deepEqual(invalidClock.paused, []);
  }
});

test("sustained opening misses or exact BadWindow stop within the existing deadline", async () => {
  for (const stderr of [
    "",
    badAttributesStderr,
    badTreeStderr,
    badWindowStderr,
  ]) {
    const timeouts = [];
    const clock = virtualTime((searchArgs, timeout, advance) => {
      assert.deepEqual(searchArgs, visibleArgs);
      timeouts.push(timeout);
      advance(timeout + (timeouts.length === 1 ? 0.5 : 0));
      throw visibleExit(stderr);
    });
    await assert.rejects(waitForVisibleWindow(title, clock.options), {
      message: `The ${title} window did not appear.`,
    });
    assert.deepEqual(timeouts, [3_000, 3_000, 3_000, 699]);
    assert.deepEqual(clock.paused, [100, 100, 100]);
    assert.equal(clock.options.now(), 9_999.5);
  }
});

test("opening never accepts a match or absence arriving at or after the deadline", async () => {
  for (const elapsed of [10_000, 10_001]) {
    for (const result of [
      "2097155",
      visibleExit(),
      visibleExit(badAttributesStderr),
    ]) {
      let attempts = 0;
      const clock = virtualTime((_args, _timeout, advance) => {
        attempts += 1;
        advance(elapsed);
        if (result instanceof Error) throw result;
        return result;
      });
      await assert.rejects(waitForVisibleWindow(title, clock.options), {
        message: `The ${title} window did not appear.`,
      });
      assert.equal(attempts, 1);
      assert.deepEqual(clock.paused, []);
    }
  }
});

test("opening leaves mismatched, partial, killed and unrelated failures fatal", async () => {
  const failures = [
    visibleExit(badAttributesStderr, {
      cmd: "xdotool search --sync --onlyvisible --name ^StarBank Reloaded$",
    }),
    visibleExit(badAttributesStderr, { code: 2 }),
    visibleExit(badAttributesStderr, { signal: "SIGKILL", killed: true }),
    visibleExit("", { signal: "SIGKILL", killed: true }),
    visibleExit(badAttributesStderr, { stdout: "2097155\n" }),
    visibleExit(
      badAttributesStderr.replace(
        "3 (X_GetWindowAttributes)",
        "3 (X_GetProperty)",
      ),
    ),
    visibleExit(badAttributesStderr.replace("BadWindow", "BadMatch")),
    visibleExit(badAttributesStderr.replace("0x20017a", "invalid")),
    visibleExit(badAttributesStderr.trimEnd()),
    visibleExit(`${badAttributesStderr}unexpected stderr\n`),
    visibleExit("unterminated diagnostic"),
    visibleExit("", { stderr: undefined }),
  ];
  for (const failure of failures) {
    let attempts = 0;
    const clock = virtualTime(() => {
      attempts += 1;
      throw failure;
    });
    await assert.rejects(
      waitForVisibleWindow(title, clock.options),
      (error) => error === failure,
    );
    assert.equal(attempts, 1);
    assert.deepEqual(clock.paused, []);
  }
});

const fixtureWindow = "2097155";
const nativeGeometry = {
  window: fixtureWindow,
  x: -42,
  y: 17,
  width: 850,
  height: 500,
  screen: 1,
};
const viewport = {
  width: 850,
  height: 500,
  devicePixelRatio: 1,
  scale: 1,
  offsetLeft: 0,
  offsetTop: 0,
};
const geometryReceipt =
  "WINDOW=2097155\nX=-42\nY=17\nWIDTH=850\nHEIGHT=500\nSCREEN=1";
const pointerReceipt = "X=383\nY=267\nSCREEN=1\nWINDOW=2097155";

test("only complete X11 receipts admit the expected window and native geometry", () => {
  assert.deepEqual(
    parseX11Geometry(geometryReceipt, fixtureWindow),
    nativeGeometry,
  );
  assert.deepEqual(parseX11Pointer(pointerReceipt), {
    window: fixtureWindow,
    x: 383,
    y: 267,
    screen: 1,
  });
  assert.equal(
    parseX11Pointer(pointerReceipt.replace("WINDOW=2097155", "WINDOW=0"))
      .window,
    "0",
  );
  assert.throws(() => parseX11Geometry(geometryReceipt, "2097156"));
  for (const invalid of [
    geometryReceipt.replace("WIDTH=850\n", ""),
    geometryReceipt.replace("HEIGHT=500", "HEIGHT=0"),
    geometryReceipt.replace("SCREEN=1", "SCREEN=-1"),
    geometryReceipt.replace("X=-42", "X=9007199254740992"),
    geometryReceipt.replace("Y=17", "Y=17.5"),
    geometryReceipt.replace("SCREEN=1", "X=-42"),
    geometryReceipt.replace("SCREEN=1", "UNEXPECTED=7"),
  ]) {
    assert.throws(() => parseX11Geometry(invalid, fixtureWindow));
  }
  for (const invalid of [
    pointerReceipt.replace("SCREEN=1\n", ""),
    pointerReceipt.replace("WINDOW=2097155", "WINDOW=-1"),
    pointerReceipt.replace("Y=267", "Y=NaN"),
    pointerReceipt.replace("Y=267", "SCREEN=1"),
    pointerReceipt.replace("Y=267", "WIDTH=850"),
  ]) {
    assert.throws(() => parseX11Pointer(invalid));
  }
});

test("CSS points use exact one-to-one native pixels and the signed window origin", () => {
  assert.deepEqual(
    nativePointerPoint(viewport, nativeGeometry, { x: 425, y: 250 }),
    { x: 425, y: 250, rootX: 383, rootY: 267, screen: 1 },
  );
  assert.deepEqual(
    nativePointerPoint(
      viewport,
      { ...nativeGeometry, x: 0, y: 0 },
      { x: 0, y: 0 },
    ),
    { x: 0, y: 0, rootX: 0, rootY: 0, screen: 1 },
  );
  assert.deepEqual(
    nativePointerPoint(viewport, nativeGeometry, { x: 849, y: 499 }),
    { x: 849, y: 499, rootX: 807, rootY: 516, screen: 1 },
  );
});

test("ambiguous scaling and unsafe points are refused before X11 input", () => {
  const inside = { x: 100, y: 100 };
  for (const invalid of [
    { ...viewport, width: 849 },
    { ...viewport, height: 499 },
    { ...viewport, devicePixelRatio: 2 },
    { ...viewport, scale: 1.25 },
    { ...viewport, offsetLeft: 0.5 },
    { ...viewport, offsetTop: 1 },
  ]) {
    assert.throws(() => nativePointerPoint(invalid, nativeGeometry, inside));
  }
  for (const point of [
    { x: -1, y: 0 },
    { x: 850, y: 0 },
    { x: 0, y: 500 },
    { x: 5.5, y: 0 },
    { x: 0, y: Number.NaN },
    { x: Number.POSITIVE_INFINITY, y: 0 },
  ]) {
    assert.throws(() => nativePointerPoint(viewport, nativeGeometry, point));
  }
  assert.throws(() =>
    nativePointerPoint(viewport, nativeGeometry, { x: 0, y: 0 }),
  );
  assert.throws(() =>
    nativePointerPoint(
      viewport,
      { ...nativeGeometry, x: Number.MAX_SAFE_INTEGER },
      inside,
    ),
  );
});
