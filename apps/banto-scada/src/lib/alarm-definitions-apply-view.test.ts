import { describe, expect, it } from "vitest";
import type {
  AlarmApplyStatus,
  AlarmDefinitions,
  AlarmSending,
  AlarmTranslationsStatus,
} from "./alarm-definitions-apply";
import {
  alarmApplyDiffOf,
  alarmApplyErrorMessage,
  alarmApplyOutcomeMessage,
  alarmComparisonText,
  alarmTranslationsOutcomeMessage,
  alarmTranslationsShownText,
  alarmTranslationsText,
} from "./alarm-definitions-apply-view";

const bit = (id: string, name = id) => ({
  id,
  name,
  source: { kind: "bit", tag: "T", bit: 0 },
});

const SENDING: AlarmSending = {
  projectId: "p1",
  definitions: [bit("a"), bit("b", "B2"), bit("c")],
  indexes: [0, 2, 3],
  hash: "h1",
};

function status(definitions: AlarmDefinitions): AlarmApplyStatus {
  return {
    definitions,
    sending: SENDING,
    refusal: null,
    excluded: [],
    comparison: "differs",
    revision: 3,
    translations: null,
  };
}

const texts = (
  comparison: AlarmTranslationsStatus["comparison"],
  count = 2,
  showing = false,
): AlarmTranslationsStatus => ({
  comparison,
  basis: null,
  textsHash: "t",
  count,
  showing,
});

const applied = (projectId: string, list: unknown[]): AlarmDefinitions => ({
  connectionId: "c",
  hubId: "hub",
  state: {
    kind: "applied",
    projectId,
    revision: 2,
    hash: "h0",
    etag: '"e"',
    appliedAtMs: 0,
    appliedBy: "op",
    applyGeneration: 1,
    definitions: list,
  },
});

describe("alarmApplyDiffOf", () => {
  it("counts added, changed and removed by definition id for the same Project", () => {
    // 上流がキーを並べ替えて返しても、同じ定義は変更に数えない。
    const same = {
      source: { bit: 0, tag: "T", kind: "bit" },
      name: "a",
      id: "a",
    };
    const diff = alarmApplyDiffOf(
      status(applied("p1", [same, bit("b"), bit("z")])),
    );
    expect(diff).toEqual({
      sent: 3,
      added: 1,
      changed: 1,
      removed: 1,
      takeover: false,
    });
  });

  it("counts everything as added when not applied and does not count a takeover", () => {
    expect(
      alarmApplyDiffOf(
        status({
          connectionId: "c",
          hubId: "hub",
          state: { kind: "not_applied" },
        }),
      ),
    ).toMatchObject({ added: 3, changed: 0, removed: 0, takeover: false });
    expect(alarmApplyDiffOf(status(applied("p0", [bit("a")])))).toMatchObject({
      sent: 3,
      added: null,
      takeover: true,
    });
  });
});

describe("alarmApplyErrorMessage", () => {
  it("maps invalid_definitions problems back to the saved definitions' ids", () => {
    const message = alarmApplyErrorMessage(
      {
        code: "alarm_rejected",
        upstream: {
          status: 400,
          body: {
            kind: "invalid_definitions",
            problems: [
              { index: 1, field: "name", code: "x", message: "長すぎます" },
              { index: 9, field: "id", code: "x", message: "?" },
            ],
          },
        },
      },
      SENDING,
    );
    expect([...message.problems]).toEqual([["b", ["name: 長すぎます"]]]);
    expect(message.text).toContain("行の分からない誤り 1 件");
  });

  it("tells once that a server refusing labels is too old", () => {
    const refused = (field: string, code: string) =>
      alarmApplyErrorMessage(
        {
          code: "alarm_rejected",
          upstream: {
            status: 400,
            body: {
              kind: "invalid_definitions",
              problems: [0, 1].map((index) => ({
                index,
                field,
                code,
                message: "?",
              })),
            },
          },
        },
        SENDING,
      );
    const old = refused("labels", "unknown_field");
    expect(old.text).toContain("種別と区分に対応していません");
    expect(old.problems.size).toBe(0);
    // 対応版が値を断ったときは、今までどおり行に付ける。
    expect(refused("labels", "out_of_range").problems.size).toBe(2);
    expect(refused("onDelayMs", "unknown_field").problems.size).toBe(2);
  });

  it("reads 412, 409, 503 and the session codes per the response table", () => {
    const rejected = (status: number, kind: string) =>
      alarmApplyErrorMessage(
        { code: "alarm_rejected", upstream: { status, body: { kind } } },
        SENDING,
      ).text;
    expect(rejected(412, "precondition_failed")).toContain(
      "ほかで適用されました",
    );
    expect(rejected(409, "revision_reused")).toContain("revision");
    expect(rejected(409, "other_project")).toContain("読み直しました");
    expect(rejected(503, "store_error")).toContain("版は変わりません");
    expect(rejected(400, "hash_mismatch")).toContain("作りの誤り");
    expect(rejected(404, "unknown_hub")).toContain("別の設備（Hub）");
    expect(
      alarmApplyErrorMessage({ code: "alarm_session_expired" }, SENDING).text,
    ).toContain("ログインが切れました");
    expect(
      alarmApplyErrorMessage({ code: "alarm_permission_denied" }, SENDING).text,
    ).toContain("権限がありません");
    expect(
      alarmApplyErrorMessage({ code: "alarm_source_provisional" }, SENDING)
        .text,
    ).toContain("警報の元");
    expect(
      alarmApplyErrorMessage({ code: "alarm_labels_unsupported" }, SENDING)
        .text,
    ).toContain("種別と区分に対応していません");
    expect(
      alarmApplyErrorMessage({ code: "alarm_labels_unconfirmed" }, SENDING)
        .text,
    ).toContain("確かめられなかった");
  });
});

describe("alarmApplyOutcomeMessage", () => {
  it("tells applied, unchanged, and the answers that did not come", () => {
    const answer = {
      connectionId: "c",
      hubId: "hub",
      etag: null,
      applied: {
        projectId: "p1",
        revision: 3,
        hash: "h1",
        appliedAtMs: 0,
        appliedBy: "op",
        applyGeneration: 2,
      },
      added: ["a"],
      changed: [],
      removed: ["z"],
      displayChanged: [],
      ended: ["z"],
    };
    expect(
      alarmApplyOutcomeMessage({
        status: "applied",
        answer: { ...answer, unchanged: false },
        translations: { status: "unchanged" },
      }).text,
    ).toBe("revision 3 を適用しました（追加 1・変更 0・削除 1・終えた回 1）。");
    expect(
      alarmApplyOutcomeMessage({
        status: "applied",
        answer: { ...answer, displayChanged: ["b", "c"], unchanged: false },
        translations: { status: "unchanged" },
      }).text,
    ).toContain("変更 0・削除 1・終えた回 1・表示だけの変更 2）");
    expect(
      alarmApplyOutcomeMessage({
        status: "applied",
        answer: { ...answer, unchanged: true },
        translations: { status: "unchanged" },
      }).text,
    ).toBe("適用済みと同じです。");
    expect(
      alarmApplyOutcomeMessage({
        status: "appliedWithoutAnswer",
        definitions: applied("p1", []),
        translations: { status: "unchanged" },
      }).tone,
    ).toBe("success");
    // 応答なし: 送った先の版を読めたときだけ「未適用」、ほかは「結果不明」（#550 オーナー）。
    const sentTo = { connectionId: "c1", hubId: "hub-1" };
    const read = applied("p1", []);
    expect(
      alarmApplyOutcomeMessage(
        { status: "notAppliedWithoutAnswer", definitions: null },
        sentTo,
      ).text,
    ).toContain("結果不明");
    expect(
      alarmApplyOutcomeMessage(
        {
          status: "notAppliedWithoutAnswer",
          definitions: { ...read, connectionId: "c1", hubId: "hub-2" },
        },
        sentTo,
      ).text,
    ).toContain("結果不明");
    expect(
      alarmApplyOutcomeMessage(
        {
          status: "notAppliedWithoutAnswer",
          definitions: { ...read, connectionId: "c2", hubId: "hub-1" },
        },
        sentTo,
      ).text,
    ).toContain("結果不明");
    expect(
      alarmApplyOutcomeMessage(
        {
          status: "notAppliedWithoutAnswer",
          definitions: { ...read, connectionId: "c1", hubId: "HUB-1" },
        },
        sentTo,
      ).text,
    ).toContain("未適用です");
    // 同じ接続・同じ Hub の id でも、上流がその Hub を知らないなら結果不明。
    expect(
      alarmApplyOutcomeMessage(
        {
          status: "notAppliedWithoutAnswer",
          definitions: {
            connectionId: "c1",
            hubId: "hub-1",
            state: { kind: "unknown_hub" },
          },
        },
        sentTo,
      ).text,
    ).toContain("結果不明");
    expect(
      alarmApplyOutcomeMessage(
        {
          status: "notAppliedWithoutAnswer",
          definitions: {
            connectionId: "c1",
            hubId: "hub-1",
            state: { kind: "not_applied" },
          },
        },
        sentTo,
      ).text,
    ).toContain("未適用です");
    expect(
      alarmApplyOutcomeMessage({ status: "refused", reason: "noDefinitions" })
        .text,
    ).toContain("bit の警報だけ");
    expect(alarmComparisonText("differs")).toBe("違う（未適用の変更あり）");
  });
});

describe("the translations (#607 L5b)", () => {
  it("says a failed translation next to the applied definitions", () => {
    const failed = alarmApplyOutcomeMessage({
      status: "alreadyApplied",
      translations: {
        status: "failed",
        error: { code: "alarm_translations_changed" },
      },
    });
    expect(failed).toMatchObject({ tone: "error", translationsFailed: true });
    expect(failed.text).toContain("定義は適用済みと同じです。");
    expect(failed.text).toContain("翻訳は適用できていません: ほかで翻訳が");
    const both = alarmApplyOutcomeMessage({
      status: "appliedWithoutAnswer",
      definitions: applied("p1", []),
      translations: { status: "applied" },
    });
    expect(both.tone).toBe("success");
    expect(both.text).toContain("翻訳も適用しました");
  });

  it("tells what the alarms show from the status read again, or nothing", () => {
    expect(alarmTranslationsShownText(null)).toBe("");
    expect(alarmTranslationsShownText(texts("withDefinitions"))).toBe("");
    expect(alarmTranslationsShownText(texts("same", 2, true))).toContain(
      "同じ翻訳",
    );
    expect(alarmTranslationsShownText(texts("differs", 2, true))).toContain(
      "別の翻訳",
    );
    for (const comparison of ["differs", "unreadable"] as const)
      expect(alarmTranslationsShownText(texts(comparison))).toContain("原文");
  });

  it("names each comparison and the outcome of the translations alone", () => {
    expect(alarmTranslationsText(texts("same", 0))).toBe("なし");
    expect(alarmTranslationsText(texts("withDefinitions", 0))).toBe("なし");
    expect(alarmTranslationsText(texts("same"))).toContain("適用済みと同じ");
    // 全部の翻訳を消したのも、未適用の変更。
    expect(alarmTranslationsText(texts("differs", 0))).toContain("未適用");
    expect(alarmTranslationsText(texts("unreadable"))).toContain("読めない");
    expect(alarmTranslationsText(texts("notStored"))).toContain("再起動");
    expect(alarmTranslationsOutcomeMessage({ status: "applied" }).tone).toBe(
      "success",
    );
    expect(alarmTranslationsOutcomeMessage({ status: "unchanged" }).tone).toBe(
      "info",
    );
    expect(
      alarmTranslationsOutcomeMessage({
        status: "refused",
        reason: "projectChanged",
      }).text,
    ).toContain("保存した Project が変わりました");
  });
});
