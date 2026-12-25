/**
 * Runtime の小窓（標準 Faceplate）の操作の行の状態（段階3の運転操作 §6・§8、
 * O3c-1）。画面の部品（designer/EquipmentOperationRows.svelte）は薄くし、
 * 押せるか・何を出すかはここで決める。書込みの可否は host が毎回決めるので、
 * ここで押せると判断しても送った結果が正となる。
 */
import {
  confirmationBinding,
  outcomeText,
  reasonText,
  SENDING_TEXT,
  taggedOutText,
  tagUnknownText,
  UNRECORDED_TEXT,
  writeConditionMet,
  writeReasonText,
  type OperationLatest,
  type OperationRow,
  type OperationView,
  type OperationWriteRequest,
  type ServerWriter,
  type WriteResult,
  serverWriterBlock,
} from "./operation";
import type { SlotPresentation } from "./slot-presentation";
import type { BatchHost } from "./operation-batch";
import type { EquipmentTag, TagoutHost } from "./tagout";
import type { ReadHub } from "./read-presentation";

/** Runtime の host（command `operation_view`・`operation_write`）と、起動時の Project。 */
export interface OperationHost {
  /** Editor の模擬の書込み（O3c-2）。小窓に「模擬」と出し、Hub へは送らない。 */
  simulated: boolean;
  projectId: string;
  projectDigest: string;
  view(equipmentId: string): Promise<OperationView>;
  write(request: OperationWriteRequest): Promise<WriteResult>;
  /** 選んで一括（screen-write-entry §6、#312 W4d）。無ければ一括のボタンは押せない。 */
  batch?: BatchHost;
  /**
   * 札掛け（equipment-tagout §7・§8、#315 T3b）。無ければ小窓の札の欄は空欄の
   * まま。Runtime は server の札、Editor は模擬の札。
   */
  tagout?: TagoutHost;
  /**
   * 今の読取りのフレームの `hub`（server の起動・Hub・世代、§7.1 の 7）。
   * 確認の小窓は開いたときの値を要求に載せ、確認の間に変われば閉じる。
   * 実の host で無い・null なら確認を開かない。Runtime の運転表示が付ける。
   */
  hub?: () => ReadHub | null;
  /**
   * ブラウザ運転端末。ログインの要否は本体のフェーズでなくブラウザの設定で決まり、
   * 画面の上端に出すので、小窓に「ログインなしで書込みできます」を出さない。
   */
  browser?: boolean;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
/**
 * Tauri の invoke から作る。どちらの command も `{ request }` を受ける。
 * `writer` は server が今 Hub へ書けるか（S9b-5c）。書けないと分かれば、
 * 照会の答えが押せるときでも、その理由で行を押せなくする（読めなければ止めない）。
 */
export function createOperationHost(
  invoke: Invoke,
  projectId: string,
  projectDigest: string,
  batch?: BatchHost,
  tagout?: TagoutHost,
  writer?: () => Promise<ServerWriter | undefined>,
): OperationHost {
  return {
    simulated: false,
    projectId,
    projectDigest,
    batch,
    tagout,
    view: async (equipmentId) => {
      const [view, now] = await Promise.all([
        invoke("operation_view", {
          request: { equipmentId },
        }) as Promise<OperationView>,
        writer ? writer().catch(() => undefined) : undefined,
      ]);
      // 書込みは server を通るので、server の理由（書き手が無い）は Hub の
      // 理由より先に出す（S9b-5 受入 気づき 1）。PR-R4 から
      // 端末は Hub を直接読まず、Hub の理由も server が答えるが、書き手が無ければ
      // Hub が読めても書けないので、順は残す。
      const block =
        !view.blocked || HUB_REASONS.has(view.blocked)
          ? serverWriterBlock(now)
          : null;
      return block ? { ...view, blocked: block } : view;
    },
    write: async (request) =>
      (await invoke("operation_write", { request })) as WriteResult,
  };
}

/** 書込みが終わるたび（失敗と、一括の行ごとを含む）に知らせる host。 */
export function notifyingOperationHost(
  host: OperationHost,
  written: () => void,
): OperationHost {
  const { batch } = host;
  return {
    ...host,
    write: (request) => host.write(request).finally(written),
    batch: batch && {
      ...batch,
      run: (request, onProgress) =>
        batch
          .run(request, (progress) => {
            written();
            onProgress(progress);
          })
          .finally(written),
    },
  };
}

/**
 * 照会の `blocked` のうち、server が Hub に問うて答えた Hub の理由（PR-R4）。
 * server の書き手の理由があればそちらを先に出す。
 */
const HUB_REASONS: ReadonlySet<string> = new Set([
  "hub_unsupported",
  "hub_unidentified",
  "hub_unreachable",
  "hub_key_invalid",
  "hub_no_reader",
]);

/**
 * 押した配置（Symbol の配置か、画面直下の表）。書込みの要求と入力の小数桁に要る。
 * `cell` は画面直下の表のセル（#312 W3b、screen-write-entry §5.3）で、要求に
 * そのまま入れ、host がそのセルの `equipmentSlot` を照合する。
 */
export interface OperationPlacement {
  screenId: string;
  objectId: string;
  cell?: { row: number; column: number };
}

/** §6: 開発・初期設定のフェーズで、押せるときに出す文。 */
export const INITIALIZING_TEXT = "初期設定中: ログインなしで書込みできます";
export const NO_PLACEMENT_TEXT = "配置から開いたときだけ操作できます";
export const LOADING_TEXT = "操作の状態を読んでいます";
/**
 * 小窓を開いている間に `operation_view` を照会し直す間隔。押せるかは
 * 認証・フェーズ・ほかの書込みで小窓の外から変わる（host が毎回決め直す）。
 */
export const OPERATION_VIEW_REFRESH_MS = 2000;

export type ViewState =
  | { status: "loading" }
  | { status: "ready"; view: OperationView }
  | { status: "error"; message: string };

/** IPC の失敗（Err の文字列など）を短い文にする。成功とはみなさない。 */
export function ipcErrorText(error: unknown): string {
  const code =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : "";
  return code
    ? `host が受け付けませんでした（${reasonText(code)}）`
    : "host に届きません";
}

/**
 * 小窓全体の押せなさと上端の文。`disabled` は押せなくする理由（null は押せる）、
 * `banner` は初期設定中の文（押せないときは出さない）。
 */
export function faceplateNotice(
  state: ViewState,
  placement: OperationPlacement | null,
  sending: boolean,
  runtime: Pick<OperationHost, "projectId" | "projectDigest"> &
    Partial<Pick<OperationHost, "simulated" | "hub" | "browser">>,
): { disabled: string | null; banner: string | null } {
  if (state.status === "loading")
    return { disabled: LOADING_TEXT, banner: null };
  if (state.status === "error")
    return {
      disabled: `操作の状態を読めません: ${state.message}`,
      banner: null,
    };
  if (state.view.blocked)
    return { disabled: viewBlockedText(state.view), banner: null };
  // host の適用中の Project が無いか、この窓の Project と違えば送らない
  // （要求の projectId・projectDigest は Runtime の Project のもの）。
  if (
    !state.view.projectId ||
    !state.view.projectDigest ||
    state.view.projectId !== runtime.projectId ||
    state.view.projectDigest !== runtime.projectDigest
  )
    return { disabled: reasonText("project_changed"), banner: null };
  // 読取りの Hub が保留なら、確認に結び付ける値が無いので開かない（§7.1 の 7）。
  if (
    runtime.simulated === false &&
    confirmationBinding({ simulated: false, hub: runtime.hub }) === null
  )
    return { disabled: reasonText("hub_pending"), banner: null };
  const banner =
    state.view.phase === "initializing" && !runtime.browser
      ? INITIALIZING_TEXT
      : null;
  if (!placement) return { disabled: NO_PLACEMENT_TEXT, banner };
  // 送信中は小窓の操作をすべて止める（2 度押し。host も端末で 1 つに限る）。
  return { disabled: sending ? SENDING_TEXT : null, banner };
}

/** 照会の `blocked` の文。`tag_unknown` は元の理由を添える（#315 T2b）。 */
export function viewBlockedText(
  view: Pick<OperationView, "blocked" | "tagUnknownCause">,
): string | null {
  if (!view.blocked) return null;
  return view.blocked === "tag_unknown"
    ? tagUnknownText(view.tagUnknownCause)
    : reasonText(view.blocked);
}

/**
 * 書込みの応答が取れないときの文。host が処理したか（送ったか）は画面から
 * 決められないので、受け付けられなかった前提で押し直しを誘わない（§5 の
 * 結果不明と同じ扱い）。自動の再送はしない。
 */
export const WRITE_UNKNOWN_TEXT =
  "結果不明。現在値と実行記録を確認してください";
/**
 * command `operation_write` の失敗を文にする。host が送る前に断ると決まって
 * いる誤りは `"runtimeOnly"`（O2b-2b）だけで、それ以外の失敗（応答の欠落・
 * IPC の断）はすべて結果不明とする。
 */
export function writeErrorText(error: unknown): string {
  return error === "runtimeOnly"
    ? "送っていません（Runtime の窓でだけ書込みできます）"
    : WRITE_UNKNOWN_TEXT;
}

/** この小窓から送った書込みの答え、または応答が取れなかったこと。 */
export type RowAnswer =
  | { kind: "result"; result: WriteResult; atMs: number }
  | {
      kind: "error";
      message: string;
      /** 確認の小窓で書くとした値。 */
      value: boolean | number;
    };

/** 操作の行に出す結果（§8）。`atMs` は区分が確定した時刻。 */
export interface RowStatus {
  /** 区分・送信中・記録できなかったことの文（並べて出す）。 */
  texts: string[];
  reason: string | null;
  atMs: number | null;
  /**
   * 要求した値（解決した値）の文。§5: 結果は設備の状態ではないので、
   * どの値についての結果かを購読値と並べて出す。送った・成立したとは
   * 限らない（拒否・結果不明でも出す）。分からなければ null。
   */
  value: string | null;
  /**
   * この小窓から送った書込みの応答が取れなかったことの注意と、その要求値。
   * 自分の操作と記録の行を照合する手段が無いので、記録の最後の行（別の
   * 操作のものかもしれない）とは分けて出し、行が変わっても消さない。
   */
  notice: { text: string; value: string | null } | null;
}

/** 要求値の文。ボタンの値なら、確認の小窓と同じ「見出し（値）」。 */
export function requestedValueText(
  value: unknown,
  row: Pick<OperationRow, "buttons"> | null,
): string | null {
  if (typeof value !== "boolean" && typeof value !== "number") return null;
  const button = row?.buttons.find((item) => item.value === value);
  return button ? `${button.label}（${String(value)}）` : String(value);
}

function latestStatus(
  latest: OperationLatest,
  row: Pick<OperationRow, "buttons"> | null,
): RowStatus {
  const outcome = latest.outcome ? outcomeText(latest.outcome) : null;
  const texts =
    latest.state === "sending"
      ? [SENDING_TEXT]
      : latest.state === "unrecorded"
        ? [UNRECORDED_TEXT, ...(outcome ? [outcome] : [])]
        : [outcome ?? outcomeText("uncertain")];
  return {
    texts,
    reason: latest.reason ? reasonText(latest.reason) : null,
    atMs: latest.state === "sending" ? null : latest.finishedAtMs,
    value: requestedValueText(latest.value, row),
    notice: null,
  };
}

/**
 * 行の結果。出どころは host の実行記録の最後の 1 件（開き直しても同じ）。
 * ただし、この小窓の直前の答えが記録に無い（記録しない拒否・記録に失敗・
 * IPC の失敗）か、記録の最後の行と違うときは、その答えを出す。
 */
export function rowStatus(
  latest: OperationLatest | null,
  answer: RowAnswer | null,
  row: Pick<OperationRow, "buttons"> | null = null,
): RowStatus | null {
  if (answer?.kind === "error") {
    // 記録の最後の行は出すが、応答を失った注意はその行で消さない（その行が
    // 自分の操作のものか、別の操作のものかを決められないため）。
    const notice = {
      text: answer.message,
      value: requestedValueText(answer.value, row),
    };
    return latest
      ? { ...latestStatus(latest, row), notice }
      : { texts: [], reason: null, atMs: null, value: null, notice };
  }
  if (
    answer &&
    (answer.result.unrecorded ||
      !answer.result.recordId ||
      answer.result.recordId !== latest?.id)
  )
    return {
      texts: [
        outcomeText(answer.result.outcome),
        ...(answer.result.unrecorded ? ["記録に失敗"] : []),
      ],
      reason: writeReasonText(answer.result),
      atMs: answer.atMs,
      value: requestedValueText(answer.result.value, row),
      notice: null,
    };
  if (!latest) return null;
  const status = latestStatus(latest, row);
  // 記録の行は札の中身・元の理由を持たないので、同じ行への答えがあればその
  // 文を出す（#315 T2b）。
  if (answer && answer.result.recordId === latest.id)
    status.reason = writeReasonText(answer.result) ?? status.reason;
  return status;
}

/** 結果の時刻（端末の時刻帯の 24 時間表記）。 */
export function operationTimeText(ms: number): string {
  return new Date(ms).toLocaleString("ja-JP", { hour12: false });
}

/**
 * 行の書ける条件（`write.when`、#311 F4a）で押せないときの理由の文。null は
 * 押せる。小窓が読む条件の slot の値（`condition`）で決め、host の照会が
 * その行を押せない（`blocked`）としたときも押せなくする（どちらかが満たさ
 * なければ書けない側に倒す）。送るときは host が条件を読み直して決める。
 */
export function rowConditionText(
  row: Pick<OperationRow, "when">,
  condition: SlotPresentation | null,
  blocked: string | null | undefined,
  /** 照会が `tagged_out` とした行の札（確認の小窓の前の検査、#315 T2b）。 */
  taggedOut?: EquipmentTag | null,
): string | null {
  // 札は書ける条件より先に出す（T3b の押せない理由の順）。
  if (blocked === "tagged_out")
    return taggedOut ? taggedOutText(taggedOut) : reasonText(blocked);
  if (row.when)
    return !condition || !writeConditionMet(row.when, condition) || blocked
      ? row.when.text
      : null;
  return blocked ? reasonText(blocked) : null;
}
