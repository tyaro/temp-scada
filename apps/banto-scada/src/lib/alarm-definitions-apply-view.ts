/**
 * 定義の作業タブの「警報サーバー」の節の文と、差分の数（#480 P6b-4b、
 * docs/design/runtime/alarm-server-connection.md §4）。画面は
 * `designer/AlarmServerApplySection.svelte`、host の口は `alarm-definitions-apply.ts`。
 */
import {
  alarmApplyRejectionOf,
  type AlarmApplyComparison,
  type AlarmApplyOutcome,
  type AlarmApplyRefusal,
  type AlarmApplyStatus,
  type AlarmDefinitions,
  type AlarmSending,
  type AlarmTranslationsApplyOutcome,
  type AlarmTranslationsOutcome,
  type AlarmTranslationsStatus,
} from "./alarm-definitions-apply";
import { alarmErrorCode } from "./alarm-server-session";

/** 適用済みと今の保存済みの Project の送る列の比べ（§4「適用先の確かめ」）。 */
export function alarmComparisonText(comparison: AlarmApplyComparison): string {
  switch (comparison) {
    case "same":
      return "同じ";
    case "differs":
      return "違う（未適用の変更あり）";
    case "otherProject":
      return "別の Project";
    case "notApplied":
      return "未適用";
    case "unknownHub":
      return "別の Hub（この警報サーバーは別の設備（Hub）用です）";
  }
}

/** 「翻訳」の行の文。 */
export function alarmTranslationsText(status: AlarmTranslationsStatus): string {
  const saved = status.count
    ? `保存した翻訳 ${status.count} 件`
    : "保存した翻訳はありません";
  switch (status.comparison) {
    case "same":
      return status.count ? `適用済みと同じ（${status.count} 件）` : "なし";
    case "differs":
      return `翻訳の変更あり（未適用、${saved}）`;
    case "withDefinitions":
      return status.count ? `${saved}。定義の適用と一緒に適用します` : "なし";
    case "unreadable":
      return `適用済みの翻訳を読めないため、警報は原文で表示します。適用し直すと置き換えます（${saved}）`;
    case "notStored":
      return `運転の表示と同じですが、適用済みの翻訳の保存ファイルが失われたか、書き換わっています。scada-server を再起動すると表示が変わります。適用し直すと保存します（${saved}）`;
  }
}

/** 適用しない理由（host の断り）。 */
export function alarmApplyRefusalText(reason: AlarmApplyRefusal): string {
  switch (reason) {
    case "unknownFile":
      return "保存した Project のファイルがありません。Project を保存してから適用してください。";
    case "invalidProject":
      return "保存した Project を読めませんでした。保存し直してから適用してください。";
    case "noDefinitions":
      return "警報サーバーへ送る定義がありません（警報サーバーが受けるのは bit の警報だけです）。";
    case "notCanonical":
      return "保存した定義に、送る形にできない数があります。値を確かめて保存し直してください。";
    case "projectChanged":
      return "確かめた後に保存した Project が変わりました。読み直しました。確かめてからもう一度押してください。";
    case "otherProject":
      return "別の Project が適用されています。引き継ぎで適用してください。";
    case "notOtherProject":
      return "今の適用は別の Project ではなくなりました。読み直しました。";
  }
}

/** 「警報サーバー未対応のため適用しません」の一覧の 1 行。 */
export function alarmExcludedText(row: {
  readonly index: number;
  readonly id: string | null;
  readonly name: string | null;
}): string {
  return `${row.index + 1} 行目 ${row.name ?? row.id ?? "（名前なし）"}`;
}

/** 差分の確認に出す数（`null` は数えられない）。 */
export interface AlarmApplyDiff {
  readonly sent: number;
  readonly added: number | null;
  readonly changed: number | null;
  readonly removed: number | null;
  /** 引き継ぎ（今の回がすべて終わる）。 */
  readonly takeover: boolean;
}

/** キーを並べた JSON（上流が並べ替えて返しても同じ定義を「変更」としない）。 */
function stable(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(stable).join(",")}]`;
  if (value && typeof value === "object")
    return `{${Object.keys(value)
      .sort()
      .map(
        (key) =>
          `${JSON.stringify(key)}:${stable((value as Record<string, unknown>)[key])}`,
      )
      .join(",")}}`;
  return JSON.stringify(value);
}

function idOf(definition: unknown): string | null {
  if (!definition || typeof definition !== "object") return null;
  const id = (definition as { id?: unknown }).id;
  return typeof id === "string" ? id : null;
}

/**
 * 差分の数を、状態に来た適用済みの定義と送る列から、定義の id で比べて出す。差分の
 * 正本は警報サーバー（適用の 200 が追加・変更・削除・終えた回を返す）で、ここは確認の
 * 目安。同じ Project が適用済みのときだけ比べ、未適用は全部が追加、別の Project は
 * 引き継ぎ（今の回がすべて終わる）として数えない。
 */
export function alarmApplyDiffOf(status: AlarmApplyStatus): AlarmApplyDiff {
  const sending = status.sending;
  const sent = sending?.definitions.length ?? 0;
  const state = status.definitions.state;
  if (!sending || state.kind === "unknown_hub")
    return { sent, added: null, changed: null, removed: null, takeover: false };
  if (state.kind === "not_applied")
    return { sent, added: sent, changed: 0, removed: 0, takeover: false };
  if (state.projectId !== sending.projectId)
    return { sent, added: null, changed: null, removed: null, takeover: true };
  const applied = new Map<string, string>();
  for (const definition of state.definitions) {
    const id = idOf(definition);
    if (id !== null) applied.set(id, stable(definition));
  }
  let added = 0;
  let changed = 0;
  const seen = new Set<string>();
  for (const definition of sending.definitions) {
    const id = idOf(definition);
    if (id === null) continue;
    seen.add(id);
    const before = applied.get(id);
    if (before === undefined) added += 1;
    else if (before !== stable(definition)) changed += 1;
  }
  const removed = [...applied.keys()].filter((id) => !seen.has(id)).length;
  return { sent, added, changed, removed, takeover: false };
}

/** 適用の結果の文と、その色合い。 */
export interface AlarmApplyMessage {
  readonly tone: "success" | "info" | "error";
  readonly text: string;
  /** `invalid_definitions` の Project の行（0 始まり）と、その行の文。 */
  /** 定義の id ごとの誤り（保存していない編集で行がずれても同じ定義に付く）。 */
  readonly problems: ReadonlyMap<string, readonly string[]>;
  /** 訳だけ適用できなかった（読み直した後に、いまの表示を文に足す）。 */
  readonly translationsFailed?: true;
}

const none: ReadonlyMap<string, readonly string[]> = new Map();

/** 適用・引き継ぎを送った先（画面が確かめた GET の接続と Hub）。 */
export interface AlarmApplyTarget {
  readonly connectionId: string;
  readonly hubId: string;
}

/**
 * 応答の無い適用の読み直しが、送った先の版か。読み直せなかった・別の接続か Hub の版なら
 * 送った先の結果は分からない。Hub の id は問い合わせに使った中継側の id なので、
 * 上流がその Hub を知らない（`unknown_hub`）ときも分からない。適用済みの版か明示的な
 * 未適用を読めたときだけ「未適用」と言える（#550 オーナー）。
 */
function readFromTarget(
  definitions: AlarmDefinitions | null,
  sentTo: AlarmApplyTarget | null,
): boolean {
  return (
    !!definitions &&
    !!sentTo &&
    definitions.connectionId === sentTo.connectionId &&
    definitions.hubId.toLowerCase() === sentTo.hubId.toLowerCase() &&
    (definitions.state.kind === "applied" ||
      definitions.state.kind === "not_applied")
  );
}

/**
 * 訳が適用できなかったときの、いまの運転の表示。適用の後に読み直した比べから決め、
 * 読み直せなければ何も言わない（alarm-translation.md §4.3）。
 */
export function alarmTranslationsShownText(
  status: AlarmTranslationsStatus | null,
): string {
  if (!status || status.comparison === "withDefinitions") return "";
  if (status.comparison === "same" || status.comparison === "notStored")
    return "読み直すと、同じ翻訳が適用されていました。";
  return status.showing
    ? "警報は適用済みの別の翻訳で表示します。"
    : "警報は原文で表示します。";
}

/** 定義の適用の文に足す、一緒に適用した訳の結果。 */
function withTranslations(
  message: AlarmApplyMessage,
  outcome: AlarmTranslationsOutcome,
): AlarmApplyMessage {
  switch (outcome.status) {
    case "applied":
      return { ...message, text: `${message.text}翻訳も適用しました。` };
    case "unchanged":
      return message;
    case "failed":
      return {
        ...message,
        tone: "error",
        text: `${message.text}翻訳は適用できていません: ${alarmApplyErrorCodeText(outcome.error.code)}`,
        translationsFailed: true,
      };
  }
}

/** 訳だけの適用の答え。 */
export function alarmTranslationsOutcomeMessage(
  outcome: AlarmTranslationsApplyOutcome,
): AlarmApplyMessage {
  switch (outcome.status) {
    case "applied":
      return {
        tone: "success",
        text: "翻訳を適用しました。警報の定義は変えていません。",
        problems: none,
      };
    case "unchanged":
      return {
        tone: "info",
        text: "適用済みの翻訳と同じです。",
        problems: none,
      };
    case "refused":
      return {
        tone: "error",
        text: alarmApplyRefusalText(outcome.reason),
        problems: none,
      };
  }
}

/** 適用・引き継ぎの答え（§4 の応答の読み分け）。`sentTo` は送った先。 */
export function alarmApplyOutcomeMessage(
  outcome: AlarmApplyOutcome,
  sentTo: AlarmApplyTarget | null = null,
): AlarmApplyMessage {
  switch (outcome.status) {
    case "applied": {
      const answer = outcome.answer;
      return withTranslations(
        answer.unchanged
          ? { tone: "info", text: "適用済みと同じです。", problems: none }
          : {
              tone: "success",
              text: `revision ${answer.applied.revision} を適用しました（追加 ${answer.added.length}・変更 ${answer.changed.length}・削除 ${answer.removed.length}・終えた回 ${answer.ended.length}${
                answer.displayChanged.length
                  ? `・表示だけの変更 ${answer.displayChanged.length}`
                  : ""
              }）。`,
              problems: none,
            },
        outcome.translations,
      );
    }
    case "alreadyApplied":
      return withTranslations(
        { tone: "info", text: "定義は適用済みと同じです。", problems: none },
        outcome.translations,
      );
    case "appliedWithoutAnswer":
      return withTranslations(
        {
          tone: "success",
          text: "警報サーバーから応答がありませんでしたが、読み直すと送った版が適用されていました（適用済み）。",
          problems: none,
        },
        outcome.translations,
      );
    case "notAppliedWithoutAnswer":
      if (!readFromTarget(outcome.definitions, sentTo))
        return {
          tone: "error",
          text: "警報サーバーから応答がありませんでした。送った先の警報サーバーの版を読み直せなかったため、適用されたかは分かりません（結果不明）。もう一度押す前に、「読み直す」で送った先の警報サーバーの版を確かめてください。",
          problems: none,
        };
      return {
        tone: "error",
        text: "警報サーバーから応答がありませんでした。読み直した版は送ったものと違うため、未適用です。表示を確かめてから、もう一度押してください。",
        problems: none,
      };
    case "refused":
      return {
        tone: "error",
        text: alarmApplyRefusalText(outcome.reason),
        problems: none,
      };
  }
}

/** 警報サーバーが断ったときの文（§4 の応答の表）。 */
function rejectionText(status: number, kind: string): string {
  if (status === 412)
    return "ほかで適用されました。読み直しました。表示を確かめてから、もう一度押してください。";
  if (status === 409 && kind === "revision_reused")
    return "revision がほかで使われていました。読み直しました。表示を確かめてから、もう一度押してください。";
  if (status === 409)
    return "今の適用が変わっていました。読み直しました。表示を確かめてから、もう一度押してください。";
  if (status === 404 && kind === "unknown_hub")
    return "この警報サーバーは別の設備（Hub）用です。適用しません。";
  if (status === 503)
    return "警報サーバーが保存できない／判定が止まっているため適用できませんでした。版は変わりません。";
  if (status === 400 && kind !== "invalid_definitions")
    return `作りの誤りです（${kind || status}）。警報サーバーが要求を受け付けませんでした。`;
  return `警報サーバーが適用を受け付けませんでした（${status} ${kind}）。`;
}

/** host の誤りの code の文（適用・引き継ぎ・状態の読み出し）。 */
export function alarmApplyErrorCodeText(code: string): string {
  switch (code) {
    case "alarm_session_expired":
      return "ログインが切れました。もう一度ログインしてから押してください。";
    case "alarm_permission_denied":
      return "この利用者には警報の定義を適用する権限がありません。";
    case "alarm_session_changed":
      return "ログインしている人が変わりました。表示とログインを確かめてから、もう一度押してください。";
    case "alarm_connection_changed":
      return "警報サーバーの接続が変わりました。読み直しました。表示とログインを確かめてから、もう一度押してください。";
    case "alarm_definitions_changed":
      return "警報サーバーに適用されている定義が変わりました。読み直しました。表示を確かめてから、もう一度押してください。";
    case "alarm_translations_changed":
      return "ほかで翻訳が適用されました。読み直しました。表示を確かめてから、もう一度押してください。";
    case "storage_failed":
      return "scada-server が保存できませんでした。前の翻訳のままです。";
    case "alarm_source_provisional":
      return "警報の元が暫定 Engine のため適用できません。server の設定で警報の元を「警報サーバー」へ切り替えてから適用してください。";
    case "alarm_labels_unsupported":
      return "この警報サーバーの版は種別と区分に対応していません。更新してください。定義は適用していません。";
    case "alarm_labels_unconfirmed":
      return "警報サーバーが種別と区分に対応した版か確かめられなかったため、送っていません。接続を確かめてから、もう一度押してください。";
    case "hub_mismatch":
      return "警報サーバーの Hub が、scada-server の中継している Hub と違うため適用しません。";
    case "hub_unidentified":
      return "scada-server が Hub の id をまだ知らないため、適用できません。";
    case "alarm_not_configured":
      return "警報サーバーが設定されていません。";
    case "alarm_key_invalid":
      return "警報サーバーの読む鍵が無効です。";
    case "alarm_certificate_mismatch":
      return "警報サーバーの証明書が設定と違います。";
    case "alarm_unreachable":
    case "alarm_uncertain":
    case "unreachable":
      return "警報サーバーに届きませんでした。";
    default:
      return `警報サーバーの処理ができませんでした（${code}）。`;
  }
}

/** 送った列の `index` 番目の定義の id（無ければ null）。 */
export function definitionIdOf(
  sending: AlarmSending,
  index: number,
): string | null {
  const definition = sending.definitions[index];
  if (typeof definition !== "object" || definition === null) return null;
  const id = (definition as { id?: unknown }).id;
  return typeof id === "string" ? id : null;
}

/**
 * 適用・引き継ぎの誤り。`invalid_definitions` の `problems` は、送った列（`sending`）の
 * 番号から定義の id へ戻す。編集中の表は保存済みの Project と行の並びが違い得るので、
 * 行の番号ではなく id で印を付ける（#550 Codex）。
 */
export function alarmApplyErrorMessage(
  error: unknown,
  sending: AlarmSending | null,
): AlarmApplyMessage {
  const rejection = alarmApplyRejectionOf(error);
  if (!rejection)
    return {
      tone: "error",
      text: alarmApplyErrorCodeText(alarmErrorCode(error)),
      problems: none,
    };
  if (rejection.status === 400 && rejection.kind === "invalid_definitions") {
    // 種別と区分を知らない版は、付いた定義の全部を断る。1 つの文にまとめる。
    if (
      rejection.problems.some(
        ({ field, code }) => field === "labels" && code === "unknown_field",
      )
    )
      return {
        tone: "error",
        text: alarmApplyErrorCodeText("alarm_labels_unsupported"),
        problems: none,
      };
    const problems = new Map<string, string[]>();
    let unplaced = 0;
    for (const problem of rejection.problems) {
      const row = sending ? definitionIdOf(sending, problem.index) : null;
      if (row === null) {
        unplaced += 1;
        continue;
      }
      const list = problems.get(row) ?? [];
      list.push(`${problem.field}: ${problem.message}`);
      problems.set(row, list);
    }
    return {
      tone: "error",
      text:
        "警報サーバーが定義を受け付けませんでした。印の付いた行を直して保存してから、もう一度押してください。" +
        (unplaced ? `（行の分からない誤り ${unplaced} 件）` : ""),
      problems,
    };
  }
  return {
    tone: "error",
    text: rejectionText(rejection.status, rejection.kind),
    problems: none,
  };
}
