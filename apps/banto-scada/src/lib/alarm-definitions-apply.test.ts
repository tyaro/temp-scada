import { describe, expect, it, vi } from "vitest";
import {
  alarmApplyRejectionOf,
  alarmDefinitionsApplyPort,
  appliedBasisOf,
  projectRowOf,
  type AlarmApplyOutcome,
  type AlarmApplyStatus,
  type AlarmDefinitions,
} from "./alarm-definitions-apply";

const APPLIED: AlarmDefinitions = {
  connectionId: "c1",
  hubId: "hub-1",
  state: {
    kind: "applied",
    projectId: "p0",
    revision: 2,
    hash: "h",
    etag: '"h-3-ab"',
    appliedAtMs: 1,
    appliedBy: "op",
    applyGeneration: 3,
    definitions: [],
  },
};

describe("alarmDefinitionsApplyPort", () => {
  it("names the Project by fileId and gives back the GET the screen showed", async () => {
    const invoke = vi.fn(async (): Promise<unknown> => ({
      status: "alreadyApplied",
    }));
    const port = alarmDefinitionsApplyPort(invoke);
    const request = {
      fileId: 7,
      definitions: APPLIED,
      projectId: "p1",
      hash: "abc",
      textsHash: "t",
      basis: "id",
      generation: 4,
    };
    await port.apply(request);
    await port.takeover(request);
    await port.applyTranslations(request);
    await port.status(7);
    const confirmed = {
      fileId: 7,
      connectionId: "c1",
      hubId: APPLIED.hubId,
      projectId: "p1",
      hash: "abc",
      textsHash: "t",
      basis: "id",
      generation: 4,
    };
    const args = {
      ...confirmed,
      applied: {
        etag: '"h-3-ab"',
        projectId: "p0",
        revision: 2,
        hash: "h",
      },
    };
    expect(invoke.mock.calls).toEqual([
      ["server_alarm_definitions_apply", args],
      ["server_alarm_definitions_takeover", args],
      ["server_alarm_translations_apply", { ...confirmed, revision: 2 }],
      ["server_alarm_definitions_status", { fileId: 7 }],
    ]);
    // 結び付ける適用済みの定義が無ければ送らない。
    invoke.mockClear();
    expect(
      await port.applyTranslations({
        ...request,
        definitions: { ...APPLIED, state: { kind: "not_applied" } },
      }),
    ).toEqual({ status: "refused", reason: "projectChanged" });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("sends no basis when nothing is applied (the first apply)", () => {
    expect(
      appliedBasisOf({ ...APPLIED, state: { kind: "not_applied" } }),
    ).toBeNull();
  });

  it("types the host's answers as they are on the wire", () => {
    // The JSON of the src-tauri test the_answers_keep_the_wire_shape_the_webview_reads.
    const refused: AlarmApplyOutcome = {
      status: "refused",
      reason: "noDefinitions",
    };
    expect(refused.status).toBe("refused");
    const status: AlarmApplyStatus = {
      definitions: APPLIED,
      sending: {
        projectId: "p1",
        definitions: [{}, {}],
        indexes: [1, 2],
        hash: "x",
      },
      refusal: null,
      excluded: [{ index: 0, id: "t1", name: "温度" }],
      comparison: "otherProject",
      revision: null,
      translations: {
        comparison: "withDefinitions",
        basis: null,
        textsHash: "t",
        count: 0,
        showing: false,
      },
    };
    expect(projectRowOf(status.sending!, 1)).toBe(2);
    expect(projectRowOf(status.sending!, 5)).toBeNull();
  });
});

describe("alarmApplyRejectionOf", () => {
  it("reads the alarm server's status, kind and fields as they came", () => {
    expect(
      alarmApplyRejectionOf({
        code: "alarm_rejected",
        message: "x",
        upstream: {
          status: 400,
          body: {
            kind: "invalid_definitions",
            problems: [
              {
                index: 1,
                id: "a2",
                field: "source.tag",
                code: "empty",
                message: "空",
              },
            ],
          },
        },
      }),
    ).toEqual({
      status: 400,
      kind: "invalid_definitions",
      problems: [
        {
          index: 1,
          id: "a2",
          field: "source.tag",
          code: "empty",
          message: "空",
        },
      ],
      currentEtag: null,
      currentProjectId: null,
    });
    expect(
      alarmApplyRejectionOf({
        code: "alarm_rejected",
        upstream: {
          status: 412,
          body: { kind: "precondition_failed", current_etag: '"e2"' },
        },
      }),
    ).toMatchObject({ status: 412, currentEtag: '"e2"' });
    expect(
      alarmApplyRejectionOf({
        code: "alarm_rejected",
        upstream: {
          status: 409,
          body: { kind: "other_project", current_project_id: "p0" },
        },
      }),
    ).toMatchObject({ kind: "other_project", currentProjectId: "p0" });
  });

  it("is null for any other error", () => {
    expect(alarmApplyRejectionOf({ code: "alarm_uncertain" })).toBeNull();
    expect(alarmApplyRejectionOf("editorOnly")).toBeNull();
    expect(alarmApplyRejectionOf(null)).toBeNull();
  });
});
