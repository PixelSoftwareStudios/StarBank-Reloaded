import { EngineWorkerClient } from "starbank-ui/engine";
import { SnapshotRefreshRequired } from "starbank-ui/engine/protocol";
import { describe, expect, it } from "vitest";
import { BrowserBankSession } from "./bank-session";

const target = { id: "document-1", revision: "9007199254740993" };
const nextRevision = "9007199254740994";
const context = {
  author: "9-S2-1-123",
  player: "9-S2-1-456",
  bank_name: "Fixture",
};
const xml = '<Bank><Signature value="synthetic-unit-signature"/></Bank>';
const snapshot = {
  kind: "snapshot",
  payload: {
    dirty: true,
    can_undo: true,
    can_redo: false,
    signature_status: "missing_context",
    sections: [],
  },
};
const checked = (signature_status: string) => ({
  kind: "signature_checked",
  payload: { signature_status },
});
interface Request {
  id: number;
  control: string;
  bytes?: ArrayBuffer;
}
interface Reply {
  result: unknown;
  document_id?: string;
  revision?: string;
  request_id?: string;
  bytes?: ArrayBuffer;
}
class SigningWorker extends EventTarget {
  readonly requests: Request[] = [];
  constructor(
    private readonly respond: (request: Request, index: number) => Reply,
  ) {
    super();
  }
  postMessage(message: unknown): void {
    const request = message as Request;
    this.requests.push(request);
    const { bytes, ...reply } = this.respond(request, this.requests.length - 1);
    const control = JSON.parse(request.control);
    queueMicrotask(() =>
      this.dispatchEvent(
        new MessageEvent("message", {
          data: {
            kind: "response",
            id: request.id,
            control: JSON.stringify({
              schema_version: 1,
              request_id: control.request_id,
              document_id: target.id,
              revision: target.revision,
              ...reply,
            }),
            ...(bytes === undefined ? {} : { bytes }),
          },
        }),
      ),
    );
  }
  terminate(): void {}
}
function fixture(respond: ConstructorParameters<typeof SigningWorker>[0]) {
  const worker = new SigningWorker(respond);
  const client = new EngineWorkerClient(worker);
  worker.dispatchEvent(
    new MessageEvent("message", {
      data: {
        kind: "ready",
        version: 1,
        info: {
          schemaVersion: 1,
          maxBankBytes: 16 * 1024,
          maxControlBytes: 16 * 1024,
        },
      },
    }),
  );
  return { worker, client, session: new BrowserBankSession(client) };
}

describe("browser signing adapter with synthetic worker replies", () => {
  it("checks only the exact revision and forwards context without mutation or XML reads", async () => {
    const statuses = [
      "unsigned",
      "malformed",
      "unsupported",
      "valid",
      "invalid",
    ] as const;
    const { worker, client, session } = fixture((_, index) => ({
      result: checked(statuses[index]),
    }));
    try {
      for (const status of statuses)
        expect(await session.checkSignature(target, context)).toBe(status);
      expect(worker.requests).toHaveLength(statuses.length);
      for (const request of worker.requests) {
        expect(request.bytes).toBeUndefined();
        expect(JSON.parse(request.control)).toMatchObject({
          document_id: target.id,
          expected_revision: target.revision,
          command: { kind: "check_signature", payload: { context } },
        });
      }
    } finally {
      client.close();
    }
  });

  it("rejects unscoped, mistyped and attachment-bearing checks", async () => {
    for (const reply of [
      { result: checked("valid"), document_id: "different" },
      { result: checked("valid"), revision: "9007199254740992" },
      { result: checked("valid"), revision: nextRevision },
      { result: checked("valid"), request_id: "different" },
      { result: checked("missing_context") },
      { result: snapshot },
      { result: checked("valid"), bytes: new ArrayBuffer(1) },
    ]) {
      const { worker, client, session } = fixture(() => reply);
      try {
        await expect(session.checkSignature(target, context)).rejects.toThrow();
        expect(worker.requests).toHaveLength(1);
      } finally {
        client.close();
      }
    }
  });

  it("projects only the acknowledged signed revision and retains the engine's untrusted context status", async () => {
    const { worker, client, session } = fixture((_, index) =>
      index === 0
        ? { result: snapshot, revision: nextRevision }
        : {
            result: {
              kind: "raw_text",
              payload: { source_encoding: "utf-16le" },
            },
            revision: nextRevision,
            bytes: new TextEncoder().encode(xml).buffer,
          },
    );
    try {
      expect(
        await session.resign("Fixture.SC2Bank", target, context),
      ).toMatchObject({
        id: target.id,
        revision: nextRevision,
        name: "Fixture.SC2Bank",
        dirty: true,
        xml,
        sourceEncoding: "utf-16le",
        engineSignatureStatus: "missing_context",
        signatureStatus: "Signing context required to verify",
      });
      expect(
        worker.requests.map(({ control }) => JSON.parse(control)),
      ).toMatchObject([
        {
          document_id: target.id,
          expected_revision: target.revision,
          command: { kind: "resign", payload: { context } },
        },
        {
          document_id: target.id,
          expected_revision: nextRevision,
          command: { kind: "raw_text" },
        },
      ]);
      expect(
        worker.requests.every((request) => request.bytes === undefined),
      ).toBe(true);
    } finally {
      client.close();
    }
  });

  it("refuses invalid mutation acknowledgements before requesting XML", async () => {
    for (const reply of [
      { result: snapshot, document_id: "different" },
      { result: snapshot, revision: "9007199254740992" },
      { result: snapshot, revision: nextRevision, bytes: new ArrayBuffer(1) },
      { result: checked("valid") },
    ]) {
      const { worker, client, session } = fixture(() => reply);
      try {
        await expect(
          session.resign("Fixture.SC2Bank", target, context),
        ).rejects.toThrow();
        expect(worker.requests).toHaveLength(1);
      } finally {
        client.close();
      }
    }
  });

  it("requires scoped refresh when a committed signature cannot be projected", async () => {
    const { client, session } = fixture((_, index) =>
      index === 0
        ? { result: snapshot, revision: nextRevision }
        : {
            result: { kind: "raw_text", payload: { source_encoding: "utf-8" } },
            revision: target.revision,
            bytes: new TextEncoder().encode(xml).buffer,
          },
    );
    try {
      await expect(
        session.resign("Fixture.SC2Bank", target, context),
      ).rejects.toMatchObject({
        target: { document_id: target.id, expected_revision: nextRevision },
      });
    } finally {
      client.close();
    }
  });

  it("preserves validation failures and stale-revision recovery without local context rules", async () => {
    const malformed = { ...context, author: " malformed " };
    for (const method of ["checkSignature", "resign"] as const) {
      for (const stale of [false, true]) {
        const { worker, client, session } = fixture(() => ({
          revision: stale ? nextRevision : target.revision,
          result: {
            kind: "error",
            payload: {
              code: stale ? "stale_revision" : "invalid_context",
              message: "Synthetic rejection",
            },
          },
        }));
        try {
          const pending =
            method === "checkSignature"
              ? session.checkSignature(target, malformed)
              : session.resign("Fixture.SC2Bank", target, malformed);
          if (stale)
            await expect(pending).rejects.toBeInstanceOf(
              SnapshotRefreshRequired,
            );
          else await expect(pending).rejects.toThrow("Synthetic rejection");
          expect(worker.requests).toHaveLength(1);
          expect(
            JSON.parse(worker.requests[0].control).command.payload.context,
          ).toEqual(malformed);
        } finally {
          client.close();
        }
      }
    }
  });
});
