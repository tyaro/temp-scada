/**
 * 札掛けの端末の側（#315 T3a、docs/design/runtime/equipment-tagout.md §5〜§8）。
 *
 * - `createTagoutHost`: Runtime の command（`tagout_list`・`tagout_history`・
 *   `tagout_place`・`tagout_remove`）と、host が送る `tagout_changed`・`server_status_changed`
 *   の知らせを包む。札は server が持ち、ここは表示のための写しだけを持つ
 *   （書込みを止める判定は host が server へ問い合わせて行う。§5）。
 * - `createSimulatedTagoutHost`: Editor の表示プレビュー・運転表示の模擬の札
 *   （§8）。webview のメモリに持ち、server には触れない。
 * - `equipmentTagView`: 機器の小窓の札の欄と操作の行の押せなさを決める純関数。
 * - `createTagoutMirror`: 一覧を読み、知らせのたびに読み直して最新の 1 つを持つ。
 */

import type { TagEvent, TagHistoryHost } from "./tag-history";

/** server の誤りのコード（Rust の `ErrorCode`）のうち札で出るもの。 */
export type TagoutErrorCode =
  | "tagged_out"
  | "tag_unknown"
  | "already_tagged"
  | "tag_changed"
  | "record_failed"
  | "auth_unavailable"
  | "alarm_permission_denied"
  | "alarm_session_expired"
  | "unknown_equipment"
  | "project_changed"
  | "invalid_request"
  | "unknown_terminal"
  | "not_registered"
  | "unreachable"
  | "server_stopped"
  | (string & {});

/** command の誤り（Rust の `ServerError`）。窓の種類の拒否は文字列で来る。 */
export interface TagoutError {
  code: TagoutErrorCode;
  message: string;
}

/**
 * 札の利用者の区分（Rust の `TagUserSource`）。本人かどうかは区分と ID で比べ、
 * 名前では比べない。
 */
export type TagUserSource = "none" | "verified" | "local" | "claimed";

export interface TagTerminal {
  /** server の端末（埋め込み）では無い。 */
  id?: string;
  name: string;
}

/** 今掛かっている札（Rust の `EquipmentTag`）。 */
export interface EquipmentTag {
  id: string;
  projectId: string;
  equipmentId: string;
  /** 掛けたときの機器番号（表示用）。 */
  equipmentCode: string;
  placedBy: string;
  /** 掛けた人の区分。無ければ未ログインと読む（旧い版の相手）。 */
  placedBySource?: TagUserSource;
  placedById?: string;
  placedAtMs: number;
  placedFrom: TagTerminal;
  reason: string;
  /** 掛けたときの書込先の外部名。 */
  targets: string[];
}

/** 札の状態を信じてよいか（Rust の `TagoutState`）。 */
export type TagoutState =
  | { state: "ready" }
  | {
      state: "needs_reconcile";
      cause: "missing" | "restored" | "mismatch" | "pending";
    }
  | { state: "unavailable"; message: string };

/** `tagout_list` の答え。 */
export interface TagList {
  tagout: TagoutState;
  tags: EquipmentTag[];
}

export interface PlaceTagInput {
  projectId: string;
  projectDigest: string;
  equipmentId: string;
  reason: string;
}

export interface RemoveTagInput {
  projectId: string;
  equipmentId: string;
  tagId: string;
  /** 掛けた本人でないときは必須（§6）。 */
  reason?: string;
}

export interface TagoutHost {
  /** Editor の模擬の札（§8）。小窓に「模擬」と出し、server には触れない。 */
  simulated: boolean;
  list(): Promise<TagList>;
  /**
   * `operator` は小窓を開いたときの利用者の鍵（`TagOperator.key`）。host は
   * 受付時の利用者と照らし、違えば断る（§7）。模擬の札は使わない。
   */
  place(input: PlaceTagInput, operator: string): Promise<EquipmentTag>;
  remove(input: RemoveTagInput, operator: string): Promise<EquipmentTag>;
  /** 札が変わったかもしれないときに呼ぶ。止める関数を返す。 */
  onChange(handler: () => void): Promise<() => void>;
  /**
   * 掛け外しを操作する利用者（tagout-operator-identity §7）。Runtime だけが
   * 持つ。Editor の模擬の札は利用者を確かめない（無い）。
   */
  operator?: () => TagOperator;
}

/** 掛ける理由の上限（Rust の `MAX_TAG_REASON_CHARS`）。 */
export const MAX_TAG_REASON_CHARS = 200;

/** host が送る「札が変わったかもしれない」の知らせ（中身は無い）。 */
export const TAGOUT_CHANGED_EVENT = "tagout_changed";
/** server の接続が変わると、札を読めるかも変わる。 */
const SERVER_STATUS_CHANGED_EVENT = "server_status_changed";

/** 利用者の区分が `none`（または区分の欄が無い旧い相手）のときの名前。 */
export const UNAUTHENTICATED_TAG_USER = "未ログイン";
/** Editor の模擬の札の掛けた人・端末（server の未ログインと同じ名前）。 */
export const SIMULATED_TAG_USER = UNAUTHENTICATED_TAG_USER;
export const SIMULATED_TAG_TERMINAL = "この端末（模擬）";

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

type Listen = (event: string, handler: () => void) => Promise<() => void>;

/** command の誤りを `TagoutError` にそろえる（窓の拒否・IPC の失敗も含む）。 */
export function asTagoutError(error: unknown): TagoutError {
  if (
    typeof error === "object" &&
    error !== null &&
    typeof (error as { code?: unknown }).code === "string"
  ) {
    const e = error as { code: string; message?: unknown };
    return {
      code: e.code,
      message: typeof e.message === "string" ? e.message : "",
    };
  }
  if (error === "runtimeOnly" || error === "editorOnly") {
    return { code: "invalid_request", message: error };
  }
  return {
    code: "unreachable",
    message: error instanceof Error ? error.message : String(error),
  };
}

async function call<T>(
  invoke: Invoke,
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  try {
    return (await invoke(command, args)) as T;
  } catch (error) {
    throw asTagoutError(error);
  }
}

/**
 * Runtime の札の host。誤りは `TagoutError` で投げる。`history` は操作履歴の窓
 * の札の行（T4c、`tagout_history`、新しい順に `limit` 件まで）。
 */
export function createTagoutHost(
  invoke: Invoke,
  listen: Listen,
  operator?: () => TagOperator,
): TagoutHost & TagHistoryHost {
  return {
    simulated: false,
    ...(operator ? { operator } : {}),
    list: () => call<TagList>(invoke, "tagout_list"),
    history: (limit) => call<TagEvent[]>(invoke, "tagout_history", { limit }),
    place: (request, operator) =>
      call<EquipmentTag>(invoke, "tagout_place", { request, operator }),
    remove: (request, operator) =>
      call<EquipmentTag>(invoke, "tagout_remove", { request, operator }),
    async onChange(handler) {
      // 片方だけ登録できたときは、それを解いてから失敗を返す（#491 オーナー）。
      const results = await Promise.allSettled([
        listen(TAGOUT_CHANGED_EVENT, handler),
        listen(SERVER_STATUS_CHANGED_EVENT, handler),
      ]);
      const stops = results.flatMap((r) =>
        r.status === "fulfilled" ? [r.value] : [],
      );
      const failed = results.find((r) => r.status === "rejected");
      if (failed) {
        stops.forEach((stop) => stop());
        throw (failed as PromiseRejectedResult).reason;
      }
      return () => stops.forEach((stop) => stop());
    },
  };
}

/**
 * 理由の前後の空白を落とし、server と同じ規則（1〜200 文字、制御文字は不可）で
 * 確かめる。空は `null`（掛けるときは必須、外すときは本人なら任意）。
 */
export function normalizeTagReason(
  reason: string,
): { ok: true; value: string | null } | { ok: false; problem: string } {
  const value = reason.trim();
  if (value === "") return { ok: true, value: null };
  if (/\p{Cc}/u.test(value)) {
    return { ok: false, problem: "理由に改行や制御文字は使えません" };
  }
  if ([...value].length > MAX_TAG_REASON_CHARS) {
    return {
      ok: false,
      problem: `理由は ${MAX_TAG_REASON_CHARS} 文字までです`,
    };
  }
  return { ok: true, value };
}

export interface SimulatedTagoutOptions {
  /** 適用中の Project の機器の機器番号。Project に無い機器は `null`。 */
  equipmentCode(projectId: string, equipmentId: string): string | null;
  now?: () => number;
  newId?: () => string;
}

/**
 * Editor の模擬の札（§8）。webview のメモリに持ち、作り直すと消える
 * （Project・モードを替えたとき）。判定は server と同じ（`already_tagged`・
 * `tag_changed`・`unknown_equipment`・理由の形）。
 */
export function createSimulatedTagoutHost(
  options: SimulatedTagoutOptions,
): Omit<TagoutHost, "place" | "remove"> & {
  /** 模擬の札は利用者を確かめない（§8）。利用者の鍵は受け取らない。 */
  place(input: PlaceTagInput): Promise<EquipmentTag>;
  remove(input: RemoveTagInput): Promise<EquipmentTag>;
  tags(): EquipmentTag[];
  /** 機器に模擬の札が掛かっているか（模擬の書込みの拒否に使う）。 */
  tagged(projectId: string, equipmentId: string): boolean;
  /** 模擬の札をすべて消す（Project・モードを替えたとき、§8）。 */
  reset(): void;
} {
  const tags: EquipmentTag[] = [];
  const handlers = new Set<() => void>();
  const now = options.now ?? (() => Date.now());
  let counter = 0;
  const newId =
    options.newId ??
    (() => globalThis.crypto?.randomUUID?.() ?? `simulated-tag-${++counter}`);
  const notify = () => handlers.forEach((handler) => handler());
  const refuse = (code: TagoutErrorCode, message: string): never => {
    throw { code, message } satisfies TagoutError;
  };
  const snapshot = (): TagList => ({
    tagout: { state: "ready" },
    tags: tags.map((tag) => ({ ...tag, targets: [...tag.targets] })),
  });
  return {
    simulated: true,
    tags: () => snapshot().tags,
    tagged: (projectId, equipmentId) =>
      tags.some(
        (t) => t.projectId === projectId && t.equipmentId === equipmentId,
      ),
    reset() {
      if (!tags.length) return;
      tags.length = 0;
      notify();
    },
    list: async () => snapshot(),
    async place(input) {
      const reason = normalizeTagReason(input.reason);
      if (!reason.ok) refuse("invalid_request", reason.problem);
      const text = reason.ok ? reason.value : null;
      if (text === null)
        return refuse("invalid_request", "理由を入れてください");
      const code = options.equipmentCode(input.projectId, input.equipmentId);
      if (code === null) {
        return refuse(
          "unknown_equipment",
          `${input.equipmentId} is not an equipment of the applied Project`,
        );
      }
      if (
        tags.some(
          (t) =>
            t.projectId === input.projectId &&
            t.equipmentId === input.equipmentId,
        )
      ) {
        return refuse("already_tagged", "the equipment already has a tag");
      }
      const tag: EquipmentTag = {
        id: newId(),
        projectId: input.projectId,
        equipmentId: input.equipmentId,
        equipmentCode: code,
        placedBy: SIMULATED_TAG_USER,
        placedAtMs: now(),
        placedFrom: { name: SIMULATED_TAG_TERMINAL },
        reason: text,
        targets: [],
      };
      tags.push(tag);
      notify();
      return { ...tag };
    },
    async remove(input) {
      const reason = normalizeTagReason(input.reason ?? "");
      if (!reason.ok) refuse("invalid_request", reason.problem);
      const index = tags.findIndex(
        (t) =>
          t.projectId === input.projectId &&
          t.equipmentId === input.equipmentId,
      );
      if (index < 0 || tags[index].id !== input.tagId) {
        return refuse("tag_changed", "the tag is not the equipment's tag");
      }
      // 模擬の利用者は全員「未ログイン」なので、外す理由は任意（server と同じ）。
      const [removed] = tags.splice(index, 1);
      notify();
      return removed;
    },
    async onChange(handler) {
      handlers.add(handler);
      return () => handlers.delete(handler);
    },
  };
}

/**
 * 一覧を読んだ結果。読めなければ `error`。`tracking` は札の変化の知らせを
 * 受けられているか（登録が済むまでは `false`。#491 オーナー）。`rereading` は
 * 知らせ・読み直しで新しい一覧を待っている間（`list` は前の一覧）。その間は
 * 前の一覧の「札なし」を信じない（札の印は残す。#494 オーナー）。
 */
export type TagoutSnapshot =
  | { kind: "loading" }
  | { kind: "loaded"; list: TagList; tracking: boolean; rereading?: boolean }
  | { kind: "failed"; error: TagoutError };

/** 札の変化の知らせを受けられないとき（登録の失敗）の誤りのコード。TS だけ。 */
export const NOT_TRACKING = "not_tracking";

/** 機器の小窓の札の欄の見え方（§7）。 */
export type EquipmentTagView =
  /** 一覧を読んでいる途中。操作の行は押せない。 */
  | { kind: "loading" }
  /** 札は無く、書込みは host の検査に任せる。「札」のボタンを出す。 */
  | { kind: "clear" }
  /** 札が掛かっている。操作の行は押せず、札の印を出す。 */
  | { kind: "tagged"; tag: EquipmentTag; checkable: boolean }
  /**
   * 札を確かめられない（server に届かない・照合待ち・読めない）。`placeable` は
   * 一覧を読めて照合待ちのとき（server は照合待ちの間も掛け外しを受ける、
   * #505 オーナー）。そのときは「札」のボタンも出して掛け直せるようにする
   * （S9b-5 受入 段 32）。書込みは照合済みを記録するまで止まったまま。
   */
  | { kind: "unknown"; reason: string; placeable: boolean };

/**
 * 機器の札の見え方。札は同じ Project の機器の id で当てる。札の状態を信じて
 * よくないとき（照合待ち・読めない）は、札があっても無くても書けないので、
 * 札があれば `tagged`（`checkable: false`）、無ければ `unknown` にする。
 */
export function equipmentTagView(
  snapshot: TagoutSnapshot,
  projectId: string,
  equipmentId: string,
): EquipmentTagView {
  if (snapshot.kind === "loading") return { kind: "loading" };
  if (snapshot.kind === "failed") {
    return {
      kind: "unknown",
      reason: tagoutErrorText(snapshot.error),
      placeable: false,
    };
  }
  const { list } = snapshot;
  const tag = list.tags.find(
    (t) => t.projectId === projectId && t.equipmentId === equipmentId,
  );
  const checkable = list.tagout.state === "ready";
  if (tag) return { kind: "tagged", tag, checkable };
  if (!checkable)
    return {
      kind: "unknown",
      reason: tagoutStateText(list.tagout),
      placeable: list.tagout.state === "needs_reconcile",
    };
  // 知らせを受けられると確かめるまで・知らせの後の読み直しが済むまでは、
  // 札の無い一覧を信じて押させない（#491・#494 オーナー）。
  if (!snapshot.tracking || snapshot.rereading) return { kind: "loading" };
  return { kind: "clear" };
}

/** 操作の行を押せないときの理由の文。押せるときは `null`。 */
export function tagBlockText(view: EquipmentTagView): string | null {
  switch (view.kind) {
    case "clear":
      return null;
    case "loading":
      return "札を確かめています";
    case "tagged":
      return `操作禁止の札が掛かっています（${tagSummary(view.tag)}）`;
    case "unknown":
      return `札を確かめられないため書けません（${view.reason}）`;
  }
}

/**
 * 札の利用者の名前（tagout-operator-identity §5）。端末の申告（`claimed`）だけ
 * 「（端末の申告）」を添え、`verified`・`local` は名前だけにする。`none` と、
 * 区分の欄が無い旧い相手（知らない区分も）は「未ログイン」と読む（§6）。
 */
export function tagUserText(
  name: string,
  source: TagUserSource | undefined,
): string {
  switch (source) {
    case "verified":
    case "local":
      return name;
    case "claimed":
      return `${name}（端末の申告）`;
    default:
      return UNAUTHENTICATED_TAG_USER;
  }
}

/** 札を掛けた人の名前（`tagUserText`）。 */
export function tagPlacedByText(tag: EquipmentTag): string {
  return tagUserText(tag.placedBy, tag.placedBySource);
}

/** 掛けた人・時刻・理由の最初の行（§7 の札の印）。 */
export function tagSummary(tag: EquipmentTag): string {
  const firstLine = tag.reason.split(/\r?\n/, 1)[0];
  return `${tagPlacedByText(tag)}・${formatTagTime(tag.placedAtMs)}・${firstLine}`;
}

/**
 * 掛け外しを操作する利用者を決める材料（端末の認証の状態）。Runtime の
 * `AuthView` から作る（`tagOperatorAuth`）。
 */
export type TagOperatorAuth =
  | { status: "loading" | "unavailable" }
  | {
      status: "ready";
      phase: "initializing" | "transitioning" | "operational";
      session: {
        kind?: string;
        /** ログイン名。 */
        id: string;
        name: string;
        /**
         * 運用で機器を操作できるか（host の `may_operate`。書込みと札で同じ
         * 規則）。読めなかったときは無い。
         */
        mayOperate?: boolean;
        /**
         * host が作る利用者の照合の鍵（`auth_resolve` の `operatorKey`。区分と
         * ID から作り、名前を含めない）。読めなかったときは無い。
         */
        operatorKey?: string;
      } | null;
    };

/** 掛ける・外す小窓に出す、操作する利用者（tagout-operator-identity §7）。 */
export interface TagOperator {
  /** 小窓に出す名前。開発・初期設定とログインなしは「未ログイン」。 */
  name: string;
  /**
   * 利用者の照合の鍵（host の `operatorKey`。区分と ID から作り、名前は含め
   * ない。未ログインは `none`）。開いた後に替わったら送らずに閉じる。開いた
   * ときの鍵を札の命令に添え、host が受付時の利用者と照らす。確かめられない
   * ときは `null`（閉じずに、送信だけを止める）。
   */
  key: string | null;
  /** 送れない理由。送れるなら `null`。 */
  blocked: string | null;
}

/** 運用で、ログイン・権限なし・ゲスト（知らないロールも）のときの文（§6）。 */
export const TAG_OPERATOR_DENIED_TEXT =
  "札の掛け外しには、機器操作の権限を持つ利用者のログインが必要です";
export const TAG_OPERATOR_UNKNOWN_TEXT =
  "利用者を確かめられないため、札を掛け外しできません";
export const TAG_OPERATOR_TRANSITIONING_TEXT =
  "運用への移行中は、札を掛け外しできません";
const NOBODY = "none";

/**
 * 操作する利用者と、送れない理由（tagout-operator-identity §3・§7）。開発・
 * 初期設定はログイン不要で「未ログイン」。運用では、host の書込みと同じ判定
 * （`mayOperate`）が無ければ送らせない。最後に決めるのは host と server。
 */
export function tagOperator(auth: TagOperatorAuth): TagOperator {
  if (auth.status !== "ready")
    return {
      name: auth.status === "loading" ? "確かめています" : "確かめられません",
      key: null,
      blocked: TAG_OPERATOR_UNKNOWN_TEXT,
    };
  if (auth.phase === "initializing")
    return { name: UNAUTHENTICATED_TAG_USER, key: NOBODY, blocked: null };
  if (auth.phase === "transitioning")
    return {
      name: UNAUTHENTICATED_TAG_USER,
      key: NOBODY,
      blocked: TAG_OPERATOR_TRANSITIONING_TEXT,
    };
  const session = auth.session;
  if (!session)
    return {
      name: UNAUTHENTICATED_TAG_USER,
      key: NOBODY,
      blocked: TAG_OPERATOR_DENIED_TEXT,
    };
  const key = session.operatorKey ?? null;
  return {
    name: session.name || session.id,
    key,
    blocked:
      session.mayOperate === false
        ? TAG_OPERATOR_DENIED_TEXT
        : session.mayOperate === true && key !== null
          ? null
          : TAG_OPERATOR_UNKNOWN_TEXT,
  };
}

/**
 * 小窓を開いた後に利用者が替わったか。前の人の操作を次の人の名前で送らない
 * よう閉じる（§7）。確かめられない間（`null`）は替わったと言わない。
 */
export function tagOperatorChanged(
  opened: string | null,
  now: string | null,
): boolean {
  return opened !== null && now !== null && opened !== now;
}

/** 札の時刻（端末の地方時、秒まで）。 */
export function formatTagTime(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

/** 札の状態を信じてよくない理由の文。`ready` は空。 */
export function tagoutStateText(state: TagoutState): string {
  switch (state.state) {
    case "ready":
      return "";
    case "needs_reconcile":
      return "scada-server の札が現場との照合を待っています";
    case "unavailable":
      return "scada-server の札の記録を読めません";
  }
}

/** 札の誤りの文（掛ける・外す小窓と札の欄に出す）。 */
export function tagoutErrorText(error: TagoutError): string {
  switch (error.code) {
    case "already_tagged":
      return "この機器にはすでに札が掛かっています";
    case "tag_changed":
      return "札が変わりました。一覧を読み直してから操作してください";
    case "record_failed":
      return "札の記録に書けなかったため、変えていません";
    case "alarm_permission_denied":
      return TAG_OPERATOR_DENIED_TEXT;
    case "alarm_session_expired":
      return "ログインが切れたか、利用者が替わったため、札は変えていません。ログインを確かめてから、もう一度操作してください";
    case "auth_unavailable":
      return "利用者を確かめられないため、札は変えていません";
    case "unknown_equipment":
      return "この機器は適用中の Project にありません";
    case "project_changed":
      return "適用中の Project が変わりました";
    case "invalid_request":
      return error.message || "入力を確かめてください";
    case "not_registered":
      return "この端末は scada-server に登録されていません";
    case "unknown_terminal":
      return "この端末の登録が失効しています";
    case "tag_unknown":
      return "札を確かめられません";
    case NOT_TRACKING:
      return "札の変化の知らせを受けられません";
    case "unreachable":
    case "server_stopped":
    default:
      return "scada-server に接続できません";
  }
}

/**
 * 掛け外しが時間切れ・切断で終わったときは、記録されたかが分からない
 * （#489 オーナー）。一覧を読み直すまで成立とも不成立とも出さない。
 */
export function isOutcomeUnknown(error: TagoutError): boolean {
  return error.code === "unreachable";
}

export interface TagoutMirror {
  current(): TagoutSnapshot;
  /**
   * 一覧を読み直す（掛け外しの後・時間切れの後）。知らせの登録に失敗して
   * いたら登録からやり直し、登録の後の読みが済むまで（または登録がまた
   * 失敗するまで）待つ。済んだ後の状態は `current()` で見る（`tracking` と
   * `failed`）。時間切れの後に札が見えないことだけで不成立と断定しない
   * （#489・#491 オーナー）。
   */
  refresh(): Promise<void>;
  stop(): void;
}

/**
 * 一覧を読み、host の知らせのたびに読み直して最新の 1 つを持つ。読み直しが
 * 重なったら、後に始めたものの答えだけを採る（遅れた古い答えで戻さない）。
 *
 * 最初の読みは表示を速くするため知らせの登録と並べて始めるが、登録が済む
 * までは `tracking: false` で、札の無い機器を押させない。登録が済んだら読み
 * 直す（登録の前の変化は知らせが来ない。#491 Codex・オーナー）。登録に失敗
 * したら `not_tracking` で「札を確かめられません」にし、`refresh` で登録から
 * やり直す。
 */
export function createTagoutMirror(
  host: TagoutHost,
  onUpdate: (snapshot: TagoutSnapshot) => void,
): TagoutMirror {
  let snapshot: TagoutSnapshot = { kind: "loading" };
  let latest = 0;
  let stopped = false;
  let unlisten: (() => void) | null = null;
  let listening: "pending" | "ok" | "failed" = "pending";
  const publish = (next: TagoutSnapshot) => {
    snapshot = next;
    onUpdate(snapshot);
  };
  const read = async () => {
    const run = ++latest;
    // 答えが届くまで前の一覧の「札なし」を信じない（#494 オーナー）。
    if (snapshot.kind === "loaded" && !snapshot.rereading)
      publish({ ...snapshot, rereading: true });
    let next: TagoutSnapshot;
    try {
      const list = await host.list();
      next = { kind: "loaded", list, tracking: listening === "ok" };
    } catch (error) {
      next = { kind: "failed", error: asTagoutError(error) };
    }
    if (stopped || run !== latest || listening === "failed") return;
    publish(next);
  };
  /** 登録し、済んだら読み直す。登録の後の読みまで待つ（#491 オーナー）。 */
  const register = async () => {
    listening = "pending";
    let stop: () => void;
    try {
      stop = await host.onChange(() => void read());
    } catch (error) {
      if (stopped) return;
      listening = "failed";
      // 進行中の読みの答えで上書きしない。
      latest++;
      publish({
        kind: "failed",
        error: { code: NOT_TRACKING, message: asTagoutError(error).message },
      });
      return;
    }
    if (stopped) {
      stop();
      return;
    }
    unlisten = stop;
    listening = "ok";
    await read();
  };
  void register();
  void read();
  return {
    current: () => snapshot,
    async refresh() {
      if (listening === "failed") {
        // 表示は先に読んで速くし（tracking: false）、登録の後の読みまで待つ。
        void read();
        await register();
        return;
      }
      await read();
    },
    stop() {
      stopped = true;
      unlisten?.();
      unlisten = null;
    },
  };
}

/**
 * 掛け外しを送り、server の答えを待つ間の文（scada-server core 設計 §6 の 8、
 * S9b-5c）。server は進行中の書込みの終わりを待ってから札を通すので、答えを
 * 受けるまで成立と見せない（#502 オーナー）。この間は取り消せない（送った
 * 要求は server が処理する）。
 */
export function tagChangePendingText(kind: "place" | "remove"): string {
  return kind === "place"
    ? "札はまだ成立していません（先に始まった書込みの終わりを待っています）"
    : "札はまだ外れていません（先に始まった書込みの終わりを待っています）";
}

/** 掛け外しを頼んだ結果（掛ける・外す小窓の表示）。 */
export type TagChangeOutcome =
  /** 成立した。小窓を閉じる。 */
  | { kind: "done" }
  /** server（か host）が断った。理由を出し、直して送り直せる。 */
  | { kind: "refused"; text: string }
  /**
   * 応答を失い、記録されたかが分からない（#489 オーナー）。この小窓からは
   * 送り直さず、「状態を再確認」だけを出す。`confirmed` は一覧を読み直せたか
   * （読み直せても、元の要求が成立したかは分からない。#492 オーナー）。
   */
  | { kind: "unknown"; confirmed: boolean; text: string };

/** 一覧を読み直す。知らせを受けられる一覧を読めたら `true`。 */
export type Reread = () => Promise<boolean>;

/** 応答を失った後の読み直しの結果の文。 */
export async function recheckTagChange(
  reread: Reread,
): Promise<Extract<TagChangeOutcome, { kind: "unknown" }>> {
  let confirmed = false;
  try {
    confirmed = await reread();
  } catch {
    confirmed = false;
  }
  return {
    kind: "unknown",
    confirmed,
    text: confirmed
      ? "応答がありませんでした。記録されたかは分かりません。一覧を読み直したので、札の欄で今の状態を確かめてください（この小窓からは送り直しません）。"
      : "応答がなく、一覧も読み直せませんでした。記録されたかは分かりません。「状態を再確認」で読み直してください（この小窓からは送り直しません）。",
  };
}

/**
 * 応答を失った掛け外しを、小窓を閉じて開き直しても送り直さないための控え
 * （#492 オーナー、#315 T2b）。同じ機器への掛ける・同じ札の外すを開き直すと
 * 「状態を再確認」だけを出す。控えは、前の要求がもう効き得ないと一覧で
 * 分かったときだけ消す（#506 オーナー）。経った時間や一覧を読めたことだけ
 * では消さない。前の要求が server の待ち行列・記録・通信のどこかに残って
 * いるかもしれず、今の一覧は前の要求が終わった証拠ではないからである。
 * 外すは、その札が一覧から消えていれば消す（外れた札は戻らないので、残った
 * 要求も `tag_changed` で成立しない）。掛けるは窓を閉じるまで消さない。別の
 * 端末の札が見えても前の要求の終わりは分からず、その札が後で外れると、
 * 残っていた前の要求と送り直した要求の両方が通り得るからである。消しても
 * 小窓は閉じるだけで、開き直して初めて送れる。
 */
/** 控えの鍵の元。掛けるは機器、外すは札で分ける。 */
export type TagChangeTarget =
  | { kind: "place"; projectId: string; equipmentId: string }
  | { kind: "remove"; tagId: string };

/** 控えの鍵。 */
export function tagChangeKey(request: TagChangeTarget): string {
  return request.kind === "place"
    ? `place\u0000${request.projectId}\u0000${request.equipmentId}`
    : `remove\u0000${request.tagId}`;
}

/**
 * 読み直した一覧（`null` は信じられる一覧が無い）から、応答を失った要求が
 * もう効き得ないと分かるか。外すはその札が無いとき。掛けるは分からない
 * （一覧の札は別の端末のものかもしれない）ので常に `false`。
 */
export function lostTagChangeSettled(
  request: TagChangeTarget,
  tags: readonly EquipmentTag[] | null,
): boolean {
  if (tags === null || request.kind === "place") return false;
  return !tags.some((tag) => tag.id === request.tagId);
}

export interface LostTagChanges {
  /** 応答を失ったことを控える。 */
  mark(key: string): void;
  lost(key: string): boolean;
  /**
   * 「状態を再確認」の後。前の要求がもう効き得なければ（`settled`）消して
   * `true` を返す。そうでなければ控えたまま `false`。
   */
  settle(key: string, settled: boolean): boolean;
}

export function createLostTagChanges(): LostTagChanges {
  const marks = new Set<string>();
  return {
    mark: (key) => void marks.add(key),
    lost: (key) => marks.has(key),
    settle(key, settled) {
      if (!settled) return false;
      marks.delete(key);
      return true;
    },
  };
}

/** 控えのある小窓を開き直したときの文。 */
export const LOST_TAG_CHANGE_REOPEN_TEXT =
  "前に送った掛け外しの応答がありませんでした。記録されたかは分かりません。「状態を再確認」で読み直してください（この小窓からは送り直しません）。";
/** 一覧は読めたが、前の要求の終わりが分からないときの文（#506 オーナー）。 */
export const LOST_TAG_CHANGE_UNSETTLED_TEXT =
  "今の一覧を読み直しましたが、前の要求の結果は分かりません。前の要求がまだ処理を待っていることもあるため、この窓では同じ掛け外しを送り直しません。札の欄・札の履歴で今の状態を確かめてください。";
/** 外す要求の控えを消せた後の文。小窓は閉じ、札の欄で確かめてから開き直す。 */
export const LOST_TAG_CHANGE_SETTLED_TEXT =
  "一覧を読み直しました。その札はもう掛かっていません（前の要求で外れたかは分かりません）。札の欄・一覧で確かめてください。";

/**
 * 掛け外しを送り、結果を決める。成立と `tag_changed`・`already_tagged` の後は
 * 一覧を読み直す。`unreachable` は記録されたかが分からないので、読み直して
 * `unknown` にする（成立とも不成立とも言わない）。
 */
export async function requestTagChange(
  send: () => Promise<unknown>,
  reread: Reread,
): Promise<TagChangeOutcome> {
  try {
    await send();
  } catch (caught) {
    const error = asTagoutError(caught);
    if (isOutcomeUnknown(error)) return recheckTagChange(reread);
    if (error.code === "tag_changed" || error.code === "already_tagged")
      await reread().catch(() => false);
    return { kind: "refused", text: tagoutErrorText(error) };
  }
  await reread().catch(() => false);
  return { kind: "done" };
}
