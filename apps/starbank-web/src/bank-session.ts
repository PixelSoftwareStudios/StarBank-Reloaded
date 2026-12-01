import type { BankEditorDocument, EditorTarget } from "starbank-ui";
import { encodeBankFileXml } from "starbank-ui/bank-encoding";
import { readBankFile } from "starbank-ui/browser";
import { type EngineInfo, EngineWorkerClient } from "starbank-ui/engine";
import {
  decodeEngineReply,
  type EngineCommand,
  type EngineDiff,
  type EngineProfile,
  type EngineProfileEdit,
  type EngineProfilePreview,
  type EngineSignatureStatus,
  type EngineSigningContext,
  type EngineSnapshot,
  type EngineSourceEncoding,
  type EngineTarget,
  type EngineValueEdit,
  type EngineValueValidationIssue,
  engineReplyError,
  engineRequest,
  profileLoadForFile,
  revisionAtLeast,
  SnapshotRefreshRequired,
} from "starbank-ui/engine/protocol";

const xmlDecoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

const signatureText: Record<EngineSignatureStatus, string> = {
  unsigned: "Unsigned",
  malformed: "Malformed signature",
  missing_context: "Signing context required to verify",
  unsupported: "Signature verification unsupported",
  valid: "Signature verified",
  invalid: "Invalid signature",
};

export type BankEditCommand = Extract<
  EngineCommand,
  {
    kind:
      | "set_values"
      | "undo"
      | "redo"
      | "reset"
      | "structure"
      | "revert"
      | "profile_apply";
  }
>;

type ProfileCommand = Extract<
  EngineCommand,
  { kind: "profile_load" | "profile_snapshot" | "profile_clear" }
>;

export interface BrowserBankDocument extends BankEditorDocument {
  readonly sourceEncoding: EngineSourceEncoding;
  readonly engineSignatureStatus: EngineSignatureStatus;
}

interface BankSnapshot {
  readonly target: EngineTarget;
  readonly snapshot: EngineSnapshot;
}

interface AcceptedBankOpen extends BankSnapshot {
  readonly name: string;
}

interface PreparedBank {
  readonly bytes: ArrayBuffer;
  readonly signatureStatus: EngineSignatureStatus;
}

export function createBankSession(): BrowserBankSession {
  return new BrowserBankSession(
    new EngineWorkerClient(
      new Worker(new URL("./engine-worker.ts", import.meta.url), {
        type: "module",
      }),
    ),
  );
}

export class BrowserBankSession {
  #sequence = 0;

  constructor(private readonly client: EngineWorkerClient) {}

  ready(): Promise<EngineInfo> {
    return this.client.ready();
  }

  close(): void {
    this.client.close();
  }

  refresh(name: string, target: EngineTarget): Promise<BrowserBankDocument> {
    return this.#update(name, { kind: "snapshot" }, target);
  }

  async acceptOpen(
    file: File,
    discardCurrent: boolean,
    previousId?: string,
  ): Promise<AcceptedBankOpen> {
    const { maxBankBytes } = await this.client.ready();
    const { bytes, name } = await readBankFile(file, maxBankBytes).catch(
      (error: unknown) => {
        if (error instanceof RangeError) throw error;
        throw new Error(
          "The bank file could not be read. Select it again and retry.",
        );
      },
    );
    const command: EngineCommand = {
      kind: "open",
      payload: discardCurrent ? { discard_current: true } : undefined,
    };
    const accepted = await this.#snapshot(command, undefined, bytes);
    if (accepted.target.document_id === previousId) {
      throw new Error("The bank engine did not acknowledge a new document.");
    }
    return { ...accepted, name };
  }

  projectOpen(accepted: AcceptedBankOpen): Promise<BrowserBankDocument> {
    return this.#project(accepted.name, accepted);
  }

  async edit(
    name: string,
    target: EditorTarget,
    command: BankEditCommand,
  ): Promise<BrowserBankDocument> {
    return this.#update(name, command, this.#target(target));
  }

  async replaceXml(
    name: string,
    target: EditorTarget,
    xml: string,
  ): Promise<BrowserBankDocument> {
    const { maxBankBytes } = await this.client.ready();
    if (xml.length > maxBankBytes) {
      throw new RangeError("This bank exceeds the engine's file size limit.");
    }
    return this.#update(
      name,
      { kind: "replace_raw_text" },
      this.#target(target),
      encodeBankFileXml(xml, "utf-8"),
    );
  }

  async openingBytes(target: EditorTarget): Promise<ArrayBuffer> {
    const { reply, bytes } = await this.#dispatch(
      { kind: "opening_raw" },
      this.#target(target),
    );
    if (
      reply.result.kind !== "raw" ||
      bytes === undefined ||
      reply.revision !== target.revision
    ) {
      throw new Error("The bank engine did not return the opening backup.");
    }
    return bytes;
  }

  async validateValues(
    target: EditorTarget,
    edits: readonly EngineValueEdit[],
  ): Promise<readonly EngineValueValidationIssue[]> {
    const { reply, bytes } = await this.#dispatch(
      { kind: "validate_values", payload: { edits } },
      this.#target(target),
    );
    if (
      reply.result.kind !== "value_validation" ||
      reply.revision !== target.revision ||
      bytes !== undefined
    ) {
      throw new Error("The bank engine did not check edits for this revision.");
    }
    return reply.result.payload.issues;
  }

  async diff(target: EditorTarget): Promise<EngineDiff> {
    const { reply } = await this.#dispatch(
      { kind: "diff" },
      this.#target(target),
    );
    if (reply.result.kind !== "diff" || reply.revision !== target.revision) {
      throw new Error(
        "The bank engine did not return changes for the requested revision.",
      );
    }
    return reply.result.payload;
  }

  async checkSignature(
    target: EditorTarget,
    context: EngineSigningContext,
  ): Promise<Exclude<EngineSignatureStatus, "missing_context">> {
    const { reply, bytes } = await this.#dispatch(
      { kind: "check_signature", payload: { context } },
      this.#target(target),
    );
    if (
      reply.result.kind !== "signature_checked" ||
      reply.revision !== target.revision ||
      bytes !== undefined ||
      reply.result.payload.signature_status === "missing_context"
    ) {
      throw new Error(
        "The bank engine did not check the supplied context for this revision.",
      );
    }
    return reply.result.payload.signature_status;
  }

  resign(
    name: string,
    target: EditorTarget,
    context: EngineSigningContext,
  ): Promise<BrowserBankDocument> {
    return this.#update(
      name,
      { kind: "resign", payload: { context } },
      this.#target(target),
    );
  }

  async loadProfile(
    target: EditorTarget,
    bankName: string,
    file: File,
    author?: string,
  ): Promise<EngineProfile> {
    const payload = profileLoadForFile(file, bankName, author);
    const bytes = await file.arrayBuffer();
    return this.#profile(target, { kind: "profile_load", payload }, bytes);
  }

  profile(target: EditorTarget): Promise<EngineProfile> {
    return this.#profile(target, { kind: "profile_snapshot" });
  }

  clearProfile(target: EditorTarget): Promise<EngineProfile> {
    return this.#profile(target, { kind: "profile_clear" });
  }

  async previewProfile(
    target: EditorTarget,
    payload: EngineProfileEdit,
  ): Promise<EngineProfilePreview> {
    const { reply } = await this.#dispatch(
      { kind: "profile_preview", payload },
      this.#target(target),
    );
    if (
      reply.result.kind !== "profile_preview" ||
      reply.revision !== target.revision
    ) {
      throw new Error(
        "The bank engine did not return a profile preview for this revision.",
      );
    }
    return reply.result.payload;
  }

  async #profile(
    target: EditorTarget,
    command: ProfileCommand,
    bytes?: ArrayBuffer,
  ): Promise<EngineProfile> {
    const { reply } = await this.#dispatch(
      command,
      this.#target(target),
      bytes,
    );
    if (reply.result.kind !== "profile" || reply.revision !== target.revision) {
      throw new Error(
        "The bank engine did not return a profile for this revision.",
      );
    }
    return reply.result.payload;
  }

  async prepare(
    target: EditorTarget,
    context?: EngineSigningContext,
  ): Promise<PreparedBank> {
    const { reply, bytes } = await this.#dispatch(
      { kind: "prepare", payload: context ? { context } : undefined },
      this.#target(target),
    );
    if (
      reply.result.kind !== "prepared" ||
      bytes === undefined ||
      reply.revision !== target.revision
    ) {
      throw new Error(
        "The bank engine did not return a prepared export for this revision.",
      );
    }
    return { bytes, signatureStatus: reply.result.payload.signature_status };
  }

  #target(target: EditorTarget): EngineTarget {
    return { document_id: target.id, expected_revision: target.revision };
  }

  async #update(
    name: string,
    command: EngineCommand,
    target?: EngineTarget,
    attachment?: ArrayBuffer,
  ) {
    return this.#project(
      name,
      await this.#snapshot(command, target, attachment),
    );
  }

  async #snapshot(
    command: EngineCommand,
    target?: EngineTarget,
    attachment?: ArrayBuffer,
  ): Promise<BankSnapshot> {
    const { reply, bytes } = await this.#dispatch(command, target, attachment);
    if (
      reply.result.kind !== "snapshot" ||
      reply.document_id === null ||
      reply.revision === null ||
      bytes !== undefined
    ) {
      throw new Error("The bank engine did not return a document.");
    }
    const { document_id, revision } = reply;
    if (
      target &&
      (command.kind === "snapshot"
        ? revision !== target.expected_revision
        : !revisionAtLeast(revision, target.expected_revision))
    ) {
      throw new Error("The bank engine did not return the requested snapshot.");
    }
    return {
      target: { document_id, expected_revision: revision },
      snapshot: reply.result.payload,
    };
  }

  async #project(
    name: string,
    { target, snapshot }: BankSnapshot,
  ): Promise<BrowserBankDocument> {
    const { document_id, expected_revision: revision } = target;
    try {
      const raw = await this.#dispatch({ kind: "raw_text" }, target);
      if (
        raw.reply.result.kind !== "raw_text" ||
        raw.bytes === undefined ||
        raw.reply.revision !== revision
      ) {
        throw new Error(
          "The bank engine did not return XML for the current document.",
        );
      }
      return projectDocument(
        name,
        document_id,
        revision,
        snapshot,
        raw.bytes,
        raw.reply.result.payload.source_encoding,
      );
    } catch (error) {
      if (error instanceof SnapshotRefreshRequired) throw error;
      throw new SnapshotRefreshRequired(target, error);
    }
  }

  async #dispatch(
    command: EngineCommand,
    target?: EngineTarget,
    bytes?: ArrayBuffer,
  ) {
    this.#sequence += 1;
    const requestId = String(this.#sequence);
    const request = engineRequest(requestId, command, target);
    const response = await this.client.request(JSON.stringify(request), bytes);
    const reply = decodeEngineReply(response.control, requestId);
    const error = engineReplyError(reply, target);
    if (error) throw error;
    if (target && target.document_id !== reply.document_id) {
      throw new Error("The bank engine returned a different document.");
    }
    return { reply, bytes: response.bytes };
  }
}

function projectDocument(
  name: string,
  id: string,
  revision: string,
  snapshot: EngineSnapshot,
  bytes: ArrayBuffer,
  sourceEncoding: EngineSourceEncoding,
): BrowserBankDocument {
  return {
    name,
    id,
    revision,
    xml: xmlDecoder.decode(bytes),
    sourceEncoding,
    engineSignatureStatus: snapshot.signature_status,
    dirty: snapshot.dirty,
    dirtySectionCount: snapshot.dirty_section_count,
    signatureStatus: signatureText[snapshot.signature_status],
    sections: snapshot.sections.map((section) => ({
      id: section.id,
      name: section.name ?? "(Unnamed section)",
      dirty: section.dirty,
      keys: section.keys.map((key) => ({
        id: key.id,
        name: key.name ?? "(Unnamed key)",
      })),
      rows: section.keys.flatMap((key) =>
        key.values.map((value) => ({
          id: value.id,
          keyId: key.id,
          name: key.name ?? "(Unnamed key)",
          childName: value.name,
          type: value.kind ?? "Opaque",
          value: value.value ?? "",
          editable: value.editable,
        })),
      ),
    })),
  };
}
