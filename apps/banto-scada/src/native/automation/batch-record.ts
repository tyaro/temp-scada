/**
 * バッチ記録（S10b B4-3、server-automation 設計 §4.5）の、実行ごとに server が控えた
 * 内容と、結果不明のときの調べ方の文。決めるのは server と Hub で、ここは文にするだけ。
 * 型は Rust の `crates/scada-server/src/automation/{status,ledger}.rs`。
 */
import type { RunRecord } from "./automations";

export interface BatchRow {
  runId: string;
  command: string;
  contractVersion: string;
  recordName: string;
  /** 送った（送るはずの）JSON のまま。`values` も同じ。 */
  batchId: string | number;
  /** 記録できたと分かったら消える（同じ値が DB にある）。 */
  values?: { column: string; value: unknown }[];
  storedAtMs: number;
  /** 送る直前の印。無ければ、確かに送っていない。 */
  sentAtMs?: number;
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

/** 結果の説明。今の実行の結果で決まる。 */
export function batchResultText({ run, batch }: AutomationBatch): string {
  switch (run.outcome) {
    case "running":
      return "処理中です。まだ結果は分かりません。";
    case "succeeded":
      return "DB に記録しました。値は DB にあるため、server の控えは消しています。";
    case "uncertain":
      return uncertainBatchText(batch.sentAtMs !== undefined, run.reason);
    default:
      return run.reason === "batch_duplicate"
        ? "同じバッチが既に DB にあるため、この実行では記録していません。下は今回送った値で、DB にある値とは違うことがあります。"
        : "この実行では DB に記録していません。下は送るはずだった値です。";
  }
}

const isSentUncertain = ({ run, batch }: AutomationBatch) =>
  run.outcome === "uncertain" && batch.sentAtMs !== undefined;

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
  return `今つながっている Hub（${connected}）は、このバッチを送った Hub ではありません。今の Hub に調査を登録すると、関係のないバッチの受付が止まります。送った Hub を開けなければ、結果不明のままにしてください。`;
}

/** 結果不明の調べ方。要らないか、調べる Hub が分からなければ空。 */
export function investigationSteps(shown: AutomationBatch): string[] {
  const { run, hubId } = shown;
  if (!isSentUncertain(shown) || hubId === undefined) return [];
  return [
    "この要求を PLC から送り直さないでください。",
    `Hub ID が ${hubId} の Hub の管理画面を開きます。ほかの Hub では調べません。`,
    run.reason === REPORTED_BY_HUB
      ? "その「DB連携」→「バッチ登録の受付と復旧」を開きます。「結果不明の調査」から、下の相関 ID の調査を探します。DB 登録受付は止まったままにします。"
      : "その「DB連携」→「バッチ登録の受付と復旧」→「送信元での応答喪失を報告」に、下の送信元 ID と相関 ID を入れて「調査を登録」を押します。DB 登録受付も止まり、ほかのバッチも記録されなくなります。",
    "DB で、この登録の取引が残っていないことを確かめます。終わる前は、行が見えなくても「記録されていない」と決められません。",
    "DB で、下の記録の名前とバッチの識別の行を探し、値を比べます。値が同じでも、前に送った同じバッチの行のことがあります。",
    "分かったことを Hub の調査に残して終え、DB 登録受付を再開します。証明できなければ「証明不能」で終えられます。",
  ];
}

export function sentValueText(value: unknown): string {
  if (typeof value === "boolean") return value ? "true" : "false";
  return typeof value === "string" ? value : JSON.stringify(value);
}
