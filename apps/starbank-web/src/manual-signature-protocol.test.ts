import assert from "node:assert/strict";
import { decodeEngineReply, engineRequest } from "starbank-ui/engine/protocol";
import { test } from "vitest";

const requestId = "synthetic-manual-signature";
const target = {
  document_id: "document-synthetic",
  expected_revision: "9007199254740993",
};
const context = {
  author: "1-S2-1-111",
  player: "1-S2-1-222",
  bank_name: "Stats",
};
function reply(result: unknown) {
  return {
    schema_version: 1,
    request_id: requestId,
    document_id: target.document_id,
    revision: target.expected_revision,
    result,
  };
}
function checked(status: unknown) {
  return reply({
    kind: "signature_checked",
    payload: { signature_status: status },
  });
}

test("manual signing requests carry exact target and explicit context", () => {
  for (const kind of ["check_signature", "resign"] as const) {
    const command = { kind, payload: { context } };
    assert.deepEqual(engineRequest(requestId, command, target), {
      schema_version: 1,
      request_id: requestId,
      ...target,
      command,
    });
  }
});

test("signature checks decode every closed status with exact revision", () => {
  for (const status of [
    "unsigned",
    "malformed",
    "missing_context",
    "unsupported",
    "valid",
    "invalid",
  ]) {
    const value = checked(status);
    assert.deepEqual(
      decodeEngineReply(JSON.stringify(value), requestId),
      value,
    );
  }
});

test("signature checks reject malformed, extra, unscoped or uncorrelated replies", () => {
  const cases = [
    checked("verified"),
    checked(null),
    checked(true),
    reply({ kind: "signature_checked" }),
    reply({ kind: "signature_checked", payload: null }),
    reply({ kind: "signature_checked", payload: {} }),
    reply({
      kind: "signature_checked",
      payload: { signature_status: "valid", context },
    }),
    reply({
      kind: "signature_checked",
      payload: { signature_status: "valid" },
      extra: true,
    }),
    { ...checked("valid"), document_id: null },
    { ...checked("valid"), revision: null },
    { ...checked("valid"), revision: 9007199254740992 },
    { ...checked("valid"), revision: "01" },
    { ...checked("valid"), request_id: "unrelated" },
  ];
  for (const value of cases) {
    assert.throws(
      () => decodeEngineReply(JSON.stringify(value), requestId),
      /invalid reply/,
    );
  }
});
