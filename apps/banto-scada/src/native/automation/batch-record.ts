/**
 * バッチ記録（S10b B4-3・B4-4、server-automation 設計 §4.5）の、実行ごとに server が
 * 控えた内容と、結果不明のときの調べ方の文。決めるのは server と Hub で、ここは文にするだけ。
 * 型は Rust の `crates/scada-server/src/automation/{status,ledger}.rs`。
 */
import type { RunRecord } from "./automations";

export interface BatchRow {
  runId: string;
  command: string;
  contractVersion: string;
  /** 結果が分からないとき、同じ番号・同じ値で自動で送り直してよい版か。 */
  resend: boolean;
  recordName: string;
  /** 送った（送るはずの）JSON のまま。`values` も同じ。 */
  batchId: string | number;
  /** 記録できたと分かったら消える（同じ値が DB にある）。 */
  values?: { column: string; value: unknown }[];
  storedAtMs: number;
  /** 送る直前の印。無ければ、この server の送信では確かに記録していない。 */
  sentAtMs?: number;
  /** 送っていて、答えを待っているか、まだ台帳に書けていない。 */
  sending: boolean;
  /**
   * `held` は人が決めるまで送らないもの。`not_recorded` は、控える前に `done` を
   * 返さなかった前の作りで、記録できなかったもの。`dropped` は、管理者が送るのを
   * やめたもの。
   */
  state: "waiting" | "held" | "recorded" | "not_recorded" | "dropped";
  /** この行が変わった回数。操作は、画面で見たときのままの行にだけ効く。 */
  changes: number;
  /** 送ろうとした回数。 */
  tries: number;
  /**
   * 最後に送ったときの相関 ID。送るたびに変わる。前の送信が結果不明のままなら、
   * その相関 ID（調べるのはそちら）。
   */
  correlationId?: string;
  /** 前に記録できなかった理由、または保留の理由。 */
  reason?: string;
  /** 管理者が最後に決めたこと。`moved` は、登録先が同じと確かめて版を替えたもの。 */
  decision?: {
    kind: "resent" | "moved" | "held" | "dropped";
    user: string;
    atMs: number;
  };
}
export interface AutomationBatch {
  /** Hub の調査で、この server を表す送信元 ID。 */
  sourceId: string;
  /** この実行の版を適用した Hub。今つながっている Hub とは限らない。 */
  hubId?: string;
  run: RunRecord;
  batch: BatchRow;
}

/** Hub が結果不明と答えた（Hub は受付を止め、調査を自分で始めている）。 */
const REPORTED_BY_HUB = "batch_result_unknown";

/**
 * 結果不明のバッチ記録の文。`sent` は送る印の有無（控える前に止まったときは
 * false）。印が無ければ、確かに記録していない。`because` は理由の括弧書き。
 */
export function uncertainBatchText(
  sent: boolean,
  reason?: string,
  because = "",
): string {
  if (!sent)
    return `途中で止まりました${because}。バッチは DB へ送っていないので、記録されていません。`;
  return reason === REPORTED_BY_HUB
    ? "バッチが DB に記録されたか分からないと、Hub が答えました。Hub の DB 登録受付は止まっています。"
    : `バッチが DB に記録されたか分かりません${because}。Hub の DB 登録受付は動いたままのことがあります。`;
}

/**
 * 送った分が DB に入ったかもしれないか。同じ番号で中身の違う行が DB にあると Hub が
 * 答えたら、送った分は入っていない（同じ番号の行は 1 つしか入らない）。
 */
export const mayBeRecorded = (batch: BatchRow) =>
  batch.sentAtMs !== undefined && batch.reason !== "batch_duplicate_differs";

/** 控えの今の状態の説明。実行の「成功」は、控えたことまでしか示さない。 */
export function batchResultText({ batch }: AutomationBatch): string {
  switch (batch.state) {
    case "waiting":
      if (batch.sending)
        return "DB へ送っています。記録されたかはまだ確定していません。";
      if (batch.sentAtMs !== undefined)
        return "前に送った分が記録されたか分からないまま、もう一度送ります。";
      return "server が控えました。DB にはまだ記録していません。順番に送ります。";
    case "recorded":
      return "DB に記録しました。値は DB にあるため、server の控えは消しています。";
    case "dropped":
      return batch.sentAtMs === undefined
        ? "管理者が送るのをやめました。server は DB に記録していません。"
        : "管理者が送るのをやめました。前に送った分が記録されたかは分かりません。";
    case "held":
      if (mayBeRecorded(batch))
        return batch.resend
          ? "前に送った分が DB に記録されたか分からないまま、保留にしています。"
          : `${uncertainBatchText(true, batch.reason)}自動では送り直しません。`;
      if (batch.reason === "batch_duplicate_differs")
        return "同じ番号で、中身の違う記録が DB にあるため、保留にしています。下の送った値は DB に入っていません。";
      if (batch.reason === "batch_duplicate_unverified")
        return "同じ番号の記録が DB にありますが、Hub が中身を比べられないため、保留にしています。";
      if (batch.reason === "batch_held_by_user")
        return "管理者が保留にしました。自動では送りません。";
      if (batch.reason === "batch_columns_changed")
        return "DB Command の列が控えたときと違うため、保留にしています。今の版へは送れません。";
      return batch.reason === "batch_duplicate"
        ? "同じ番号のバッチが既に DB にあるため、保留にしています。下は送った値で、DB にある値とは違うことがあります。"
        : "DB に記録できなかったため、保留にしています。自動では送り直しません。";
    default:
      return "この実行では DB に記録していません。下は送るはずだった値です。";
  }
}

const isSentUncertain = ({ batch }: AutomationBatch) =>
  batch.state === "held" && mayBeRecorded(batch);

/**
 * 調べる Hub が今の Hub でないときの注意。`connected` は今つながっている Hub で、
 * つながっていないか、状態を読めていなければ undefined。
 */
export function otherHubText(
  shown: AutomationBatch,
  connected?: string,
): string | null {
  if (!isSentUncertain(shown)) return null;
  if (shown.hubId === undefined)
    return "どの Hub へ送ったか分かりません。確かめられるまで、どの Hub にも調査を登録せず、結果不明のままにしてください。";
  if (connected === undefined || connected === shown.hubId) return null;
  if (shown.batch.resend)
    return `今つながっている Hub（${connected}）は、このバッチを送った Hub ではありません。送った Hub の DB で確かめてください。`;
  return `今つながっている Hub（${connected}）は、このバッチを送った Hub ではありません。今の Hub に調査を登録すると、関係のないバッチの受付が止まります。送った Hub を開けなければ、結果不明のままにしてください。`;
}

const inDatabase = [
  "DB で、この登録の取引が残っていないことを確かめます。終わる前は、行が見えなくても「記録されていない」と決められません。",
  "DB で、下の記録の名前とバッチの識別の行を探し、値を比べます。値が同じでも、前に送った同じバッチの行のことがあります。",
];
const decideLast =
  "この窓の「保留のバッチ」で決めます。値まで同じ行があれば「送るのをやめる」、行が無いと確かめられたら「もう一度送る」を選びます。分からなければ保留のままにします。";

/** 結果不明の調べ方。要らないか、調べる Hub が分からなければ空。 */
export function investigationSteps(shown: AutomationBatch): string[] {
  const { batch, hubId } = shown;
  if (!isSentUncertain(shown) || hubId === undefined) return [];
  if (batch.resend)
    return [
      `Hub ID が ${hubId} の Hub の、記録先の DB で確かめます。Hub の「送信元での応答喪失を報告」は使いません（登録すると、ほかのバッチの受付も止まります）。`,
      ...inDatabase,
      decideLast,
    ];
  return [
    `Hub ID が ${hubId} の Hub の管理画面を開きます。ほかの Hub では調べません。`,
    batch.reason === REPORTED_BY_HUB
      ? "その「DB連携」→「バッチ登録の受付と復旧」を開きます。「結果不明の調査」から、下の相関 ID の調査を探します。DB 登録受付は止まったままにします。"
      : "その「DB連携」→「バッチ登録の受付と復旧」→「送信元での応答喪失を報告」に、下の送信元 ID と相関 ID を入れて「調査を登録」を押します。DB 登録受付も止まり、再開するまで、ほかのバッチは server の控えに溜まります。",
    ...inDatabase,
    "分かったことを Hub の調査に残して終え、DB 登録受付を再開します。証明できなければ「証明不能」で終えられます。",
    decideLast,
  ];
}

export function sentValueText(value: unknown): string {
  if (typeof value === "boolean") return value ? "true" : "false";
  return typeof value === "string" ? value : JSON.stringify(value);
}
