import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

const native = new URL("../src-tauri/", import.meta.url);
const build = await readFile(new URL("build.rs", native), "utf8");
const desktop = await readFile(new URL("src/desktop.rs", native), "utf8");
const capability = JSON.parse(
  await readFile(new URL("capabilities/main.json", native), "utf8"),
);

function verifyContract(buildSource, handlerSource, main) {
  const commandBody = /\.commands\(&\[([\s\S]*?)\]\)/.exec(buildSource)?.[1];
  const handlerBody = /tauri::generate_handler!\[([\s\S]*?)\]/.exec(
    handlerSource,
  )?.[1];
  assert(
    commandBody && handlerBody,
    "Expected the literal Tauri command lists",
  );
  assert.match(commandBody.replaceAll(/"[a-z_]+"/g, ""), /^[\s,]*$/);
  const commands = Array.from(
    commandBody.matchAll(/"([a-z_]+)"/g),
    ([, command]) => command,
  );
  const handlers = handlerBody
    .split(",")
    .map((path) => path.trim())
    .filter(Boolean)
    .map((path) => {
      const match = /^(?:[a-z_]+::)+([a-z_]+)$/.exec(path);
      assert(match, `Expected a literal native command path: ${path}`);
      return match[1];
    });
  assert(commands.includes("can_browse_bank_backups"));
  assert.equal(new Set(commands).size, commands.length);
  assert.equal(new Set(handlers).size, handlers.length);
  assert.deepEqual(
    new Set(commands),
    new Set(handlers),
    "AppManifest and registered command handlers must agree",
  );
  assert.equal(main.local, true);
  assert.deepEqual(main.webviews, ["main"]);
  assert.equal("remote" in main, false);
  assert.deepEqual(
    new Set(
      main.permissions.filter((permission) => permission.startsWith("allow-")),
    ),
    new Set(commands.map((command) => `allow-${command.replaceAll("_", "-")}`)),
    "The local main webview must have exactly the declared native permissions",
  );
}

test("Tauri native commands and local main permissions stay connected", () => {
  verifyContract(build, desktop, capability);
});

test("the command contract rejects the missing history manifest and permission entries", () => {
  assert.throws(() =>
    verifyContract(
      build.replace('"can_browse_bank_backups",', ""),
      desktop,
      capability,
    ),
  );
  assert.throws(() =>
    verifyContract(build, desktop, {
      ...capability,
      permissions: capability.permissions.filter(
        (permission) => permission !== "allow-can-browse-bank-backups",
      ),
    }),
  );
});
