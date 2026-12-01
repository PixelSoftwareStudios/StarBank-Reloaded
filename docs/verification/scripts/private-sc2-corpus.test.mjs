// Run on a POSIX host with the native protocol example, CLI and release WASM pair
// built from the same revision. Pass those four paths in that order.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  unlinkSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const runner = fileURLToPath(
  new URL("private-sc2-corpus.mjs", import.meta.url),
);
const script = fileURLToPath(import.meta.url);
const context = {
  author: "1-S2-1-1001",
  player: "2-S2-1-2002",
  bank_name: "AdapterParity",
};
const projection = [
  [
    "星",
    [
      [
        "值😀",
        [
          ["Value", "int", "9007199254740993"],
          ["Value", "string", "& 🙂,007"],
        ],
      ],
    ],
  ],
];
const signature = "B19D9C042524092B16FDC91EC5D3BC6085D26383";
const formats = [
  [
    "utf-8",
    "UTF-8",
    "530f58020a62ab8d201fe084054bd7d55e297e13299452c1484a1ac9857ad4fe",
  ],
  [
    "utf-16le",
    "UTF-16",
    "2bc093ad01d2c655fc024dd500d27d71d52490ab1be0ae2c0136e21459a749f9",
  ],
  [
    "utf-16be",
    "UTF-16BE",
    "77cc65cb5ff8120be2c0c1d2d0f1e0d12c077c876fb9ee0c5bc05fe9284b0630",
  ],
];
const privateMarker = "SYNTHETIC CHILD OUTPUT MUST STAY PRIVATE";
const shimSource = "STARBANK_CORPUS_TEST_SOURCE";
const shimCli = "STARBANK_CORPUS_TEST_CLI";
const shimFault = "STARBANK_CORPUS_TEST_FAULT";

function encode(xml, encoding) {
  if (encoding === "utf-8") return Buffer.from(xml);
  const bytes = Buffer.from(`\uFEFF${xml}`, "utf16le");
  return encoding === "utf-16le" ? bytes : bytes.swap16();
}

function digest(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function fixture(folder, [encoding, declaration, signedSha256]) {
  // The committed adapter parity vectors supply independent expected signed digests.
  const opening = [
    `<?xml version="1.0" encoding="${declaration}"?>`,
    "<!-- snow 雪😀 -->",
    "<Bank version = '1'><Section name = '星'><Key name='值😀'>",
    '<Value int = "9007199254740993"/><!-- sibling -->',
    "<Value string='&amp; &#x1F642;,007'/></Key></Section></Bank>",
    "",
  ].join("\r\n");
  const signed = encode(
    opening.replace("</Bank>", `<Signature value="${signature}"/></Bank>`),
    encoding,
  );
  assert.equal(digest(signed), signedSha256);
  const signedInput = encoding === "utf-8";
  const bytes = signedInput ? signed : encode(opening, encoding);
  const path = `${encoding}.SC2Bank`;
  writeFileSync(join(folder, path), bytes);
  return {
    path,
    kind: "bank",
    byteLength: bytes.length,
    sha256: digest(bytes),
    source: {
      origin: "synthetic",
      capture: "Authored adapter parity vector",
      authorization: "Repository synthetic fixture",
      expectationSource: "Independent digests in ADAPTER_PARITY.md",
    },
    context,
    expected: {
      encoding,
      signatureStatus: signedInput ? "valid" : "unsigned",
      projection,
      signedSha256,
    },
  };
}

function run(binary, args, options = {}) {
  const result = spawnSync(binary, args, {
    timeout: 30_000,
    encoding: "utf8",
    ...options,
  });
  assert.ifError(result.error);
  assert.equal(result.signal, null);
  return result;
}

function inject(args) {
  const [command, source] = args;
  const fault = process.env[shimFault];
  assert.equal(source, process.env[shimSource]);
  const real = run(process.env[shimCli], args);
  const target = fault === "sign-plan" ? "sign" : "export";
  if (command !== target) {
    process.stdout.write(real.stdout);
    process.exitCode = real.status;
    return;
  }
  assert.equal(real.status, 0);
  assert(args.includes("--dry-run"));
  process.stderr.write(`${privateMarker} ${source}\n`);
  if (fault === "transient-entry") {
    const transient = `${source}.transient`;
    writeFileSync(transient, "synthetic effect", { flag: "wx" });
    unlinkSync(transient);
    process.stdout.write(privateMarker);
    process.exitCode = 4;
    return;
  }
  const report = JSON.parse(real.stdout);
  if (fault === "export-digest")
    report.result.diff.after_sha256 = "f".repeat(64);
  else {
    assert.equal(fault, "sign-plan");
    report.result.effect.kind = "create_new";
  }
  process.stdout.write(JSON.stringify(report));
}

function shellArgument(path) {
  return `'${path.replaceAll("'", "'\\''")}'`;
}

function verify(args) {
  assert.equal(
    args.length,
    4,
    "usage: private-sc2-corpus.test.mjs NATIVE_PROTOCOL CLI WASM_JS WASM_BINARY",
  );
  const [native, cli, wasmJs, wasmBinary] = args.map((path) => resolve(path));
  const scratch = mkdtempSync(
    join(realpathSync(tmpdir()), "starbank-corpus-test-"),
  );
  try {
    const folder = join(scratch, "fixtures");
    mkdirSync(folder);
    const manifest = join(folder, "manifest.json");
    const cases = formats.map((format) => fixture(folder, format));
    const writeManifest = (cases) =>
      writeFileSync(manifest, JSON.stringify({ schemaVersion: 1, cases }));
    writeManifest(cases);
    const entries = readdirSync(folder).sort();
    const launch = (command, env) =>
      run(
        process.execPath,
        [runner, manifest, native, command, wasmJs, wasmBinary],
        { env },
      );

    const positive = launch(cli);
    assert.equal(positive.status, 0, positive.stderr);
    assert.equal(positive.stderr, "");
    assert.match(
      positive.stdout,
      /^Passed 3 synthetic banks, .* Failed 0\. CLI bank checks: 3\. Export dry-runs: 3\. Sign dry-runs: 3\.$/m,
    );

    const [selected] = cases;
    writeManifest([selected]);
    const shim = join(scratch, "cli-shim");
    writeFileSync(
      shim,
      `#!/bin/sh\nexec ${shellArgument(process.execPath)} ${shellArgument(script)} --inject "$@"\n`,
      { mode: 0o700 },
    );
    for (const [fault, diagnostic] of [
      [
        "export-digest",
        "CLI dry-run checksum or signature differed from native and WASM",
      ],
      ["sign-plan", "CLI dry-run did not return the expected preparation plan"],
      ["transient-entry", "bank fixture directory changed during verification"],
    ]) {
      // Separate the mutation from the baseline even on coarse timestamp filesystems.
      const earlier = new Date("2000-01-01T00:00:00Z");
      utimesSync(folder, earlier, earlier);
      const negative = launch(shim, {
        ...process.env,
        [shimCli]: cli,
        [shimSource]: join(folder, selected.path),
        [shimFault]: fault,
      });
      assert.equal(negative.status, 1);
      assert.equal(negative.stderr, `Case 1: ${diagnostic}\n`);
      assert(!negative.stdout.includes(privateMarker));
      assert(!negative.stdout.includes(folder));
    }
    assert.deepEqual(readdirSync(folder).sort(), entries);
    for (const bank of cases)
      assert.equal(digest(readFileSync(join(folder, bank.path))), bank.sha256);
    console.log(
      "Private corpus runner passed three synthetic encodings and three redacted CLI fault controls.",
    );
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

const args = process.argv.slice(2);
if (args[0] === "--inject") inject(args.slice(1));
else verify(args);
