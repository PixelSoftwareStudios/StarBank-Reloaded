import { renderToStaticMarkup } from "react-dom/server";
import {
  decodeEngineReply,
  type EngineOccurrenceDiff,
} from "starbank-ui/engine/protocol";
import { describe, expect, it, vi } from "vitest";
import EditorDiff from "../../../packages/starbank-ui/src/editor/editor-diff";

const snapshot = { parent: null, name: "Fixture", value: null };
const entry = (
  change: EngineOccurrenceDiff["change"],
  can_revert: boolean,
): EngineOccurrenceDiff => ({
  id: "1",
  kind: "section",
  change,
  can_revert,
});

describe("engine-authorized occurrence revert controls", () => {
  it("requires a boolean revert decision in every decoded diff row", () => {
    const decode = (can_revert: unknown) =>
      decodeEngineReply(
        JSON.stringify({
          schema_version: 1,
          request_id: "diff-test",
          document_id: "1",
          revision: "1",
          result: {
            kind: "diff",
            payload: {
              source_changed: true,
              changes: [
                {
                  id: "1",
                  kind: "section",
                  change: { kind: "removed", payload: snapshot },
                  can_revert,
                },
              ],
            },
          },
        }),
        "diff-test",
      );
    for (const decision of [true, false])
      expect(decode(decision).result.kind).toBe("diff");
    for (const invalid of [undefined, null, "true", 1, {}])
      expect(() => decode(invalid)).toThrow();
  });

  it("shows changed and removed actions only when authorized, and never for added rows", () => {
    for (const kind of ["changed", "removed", "added"] as const) {
      const change =
        kind === "changed"
          ? { kind, payload: { before: snapshot, after: snapshot } }
          : { kind, payload: snapshot };
      for (const canRevert of [true, false]) {
        const html = renderToStaticMarkup(
          <EditorDiff
            diff={{ source_changed: true, changes: [entry(change, canRevert)] }}
            sections={[]}
            busy={false}
            onRevert={vi.fn()}
            onDismiss={vi.fn()}
          />,
        );
        expect(html.includes('aria-label="Revert section Fixture"')).toBe(
          canRevert && kind !== "added",
        );
      }
    }
  });
});
