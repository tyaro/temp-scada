/**
 * 暫定 Engine の扱いと「警報の元」の切替の保留を画面に出す（#480 P6b-5b、
 * docs/design/runtime/alarm-server-connection.md §5.1・§7・§8 の 7）。
 *
 * host（`src-tauri/src/alarm_gate.rs`）が決めた `ProvisionalGateStatus` を、上端の
 * 状態・帯・一覧の窓・server の設定の「警報の元」に出す文へ写す純関数と、その読み方
 * （`server_alarm_snapshot.gate`・event `server_alarm_gate`・`server_alarm_gate_recheck`）。
 * 保留の間は「切替保留・判定状態未確認」と出し、「判定停止」とは書かない（判定が
 * 止まったと確かめていないため）。
 *
 * 共有の端末（#480 P6b-5c）は自分の暫定 Engine を持たないので、server が写しの状態で
 * 届けた server の PC の扱い（`MirrorStatus.provisionalGate`）を文だけ出す。
 * 「確かめ直す」「暫定に戻す」は server の PC の操作で、共有の端末には出さない。
 */

import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";
import type {
  ProvisionalGateStatus,
  ServerAlarmSnapshot,
  ServerFeedInvoke,
  ServerFeedListen,
} from "./server-alarm-feed";

export const GATE_PENDING_TEXT = "切替保留・判定状態未確認";
export const GATE_JUDGING_TEXT = "警報サーバーが判定しています";
export const GATE_JUDGING_GUIDANCE =
  "この PC の暫定 Engine は動かしていません。server の設定の「警報の元」を「警報サーバー」に切り替えてください。";
/** 共有の端末で警報サーバーが判定しているとき（P6b-5c）。切替は server の PC で行う。 */
export const SHARED_GATE_JUDGING_GUIDANCE =
  "scada-server の PC の暫定 Engine は動かしていません。「警報の元」の切替は scada-server の PC で行います。";
/** `provisional` の共有の端末（§5.1）。暫定 Engine は server の PC でだけ動く。 */
export const SHARED_PROVISIONAL_TEXT =
  "警報は scada-server の PC で確認してください";

/**
 * Engine の状態の代わりに上端・帯へ出すもの（`provisionalGateView` の扱いか、
 * `provisional` の共有の端末）。出す所ごとに言語が違い得るので、文でなく名前で渡す。
 */
export type AlarmOverride = ProvisionalGateView["kind"] | "sharedProvisional";

export function alarmOverrideText(
  override: AlarmOverride,
  locale: DisplayLocale = "ja",
): string {
  switch (override) {
    case "pending":
      return m.alarm_held_pending({}, { locale });
    case "judging":
      return m.alarm_held_judging({}, { locale });
    case "sharedProvisional":
      return m.alarm_shared_provisional({}, { locale });
  }
}

/** 確かめられなかった理由（host の `reason`）の文。表に無い符号は符号のまま添える。 */
const GATE_REASON_TEXT: Readonly<Record<string, string>> = {
  unchecked: "まだ警報サーバーに確かめていません",
  unknown_hub: "警報サーバーがこの Hub を知りません",
  hub_mismatch: "警報サーバーは別の設備（Hub）用です",
  engine_hub_unknown: "暫定 Engine の読む Hub を確かめられません",
  alarm_unreachable: "警報サーバーに届きません",
  alarm_key_invalid: "警報サーバーの読む鍵が無効です",
  alarm_certificate_mismatch: "警報サーバーの証明書が変わりました",
  alarm_rejected: "警報サーバーが要求を受け付けませんでした",
  profile_corrupt: "警報サーバーの設定のファイルを読めません",
  storage_failed: "警報サーバーの設定か読む鍵を読めません",
  server_stopped: "scada-server が止まっています",
  not_embedded: "この端末は scada-server を動かしていません",
};

export function gateReasonText(reason: string | null): string | null {
  if (!reason) return null;
  return GATE_REASON_TEXT[reason] ?? `確かめられませんでした（${reason}）`;
}

export interface ProvisionalGateView {
  readonly kind: "pending" | "judging";
  /** 上端・帯・一覧の 1 段目。 */
  readonly heading: string;
  /** 2 段目（理由か案内）。 */
  readonly detail: string | null;
}

/**
 * 画面に出す扱い。`running`・`notConfigured`・保留の無い `alarmServer` は何も出さない
 * （null、今の Engine・写しの状態のまま）。
 * - `switchPending`（§7 ①〜③）と `pendingUnverified` → 「切替保留・判定状態未確認」。
 * - `alarmServerJudging` → 「警報サーバーが判定しています」と「警報の元」の切替への案内
 *   （`shared` の端末では、切替は server の PC で行うという案内）。
 */
export function provisionalGateView(
  status: ProvisionalGateStatus | null | undefined,
  options: { readonly shared?: boolean } = {},
): ProvisionalGateView | null {
  if (!status) return null;
  if (status.switchPending)
    return {
      kind: "pending",
      heading: GATE_PENDING_TEXT,
      detail:
        gateReasonText(status.reason) ??
        (options.shared
          ? "警報定義の適用状態を確認できていません。サーバー端末で警報サーバーとの接続、定義の適用状態、監視先の Project を確認してください。"
          : "警報定義の適用状態を確認できていません。警報サーバーとの接続を確認して「確かめ直す」を押してください。保留が続く場合は Editor で定義の適用状態を確認してください。適用済みと同じなのに続くときは、この PC の監視先が別の Project のままのことがあります。保存済みの運転用 Project か、未確認の警報が残っていないかを確かめ、Editor 上端の「警報を適用」で切り替えてください（「警報サーバーへ適用」とは別のボタン）。この PC の監視先と警報の記録が切り替わります。"),
    };
  switch (status.gate) {
    case "pendingUnverified":
      return {
        kind: "pending",
        heading: GATE_PENDING_TEXT,
        detail: gateReasonText(status.reason ?? "unchecked"),
      };
    case "alarmServerJudging":
      return {
        kind: "judging",
        heading: GATE_JUDGING_TEXT,
        detail: options.shared
          ? SHARED_GATE_JUDGING_GUIDANCE
          : GATE_JUDGING_GUIDANCE,
      };
    default:
      return null;
  }
}

/**
 * 止めている暫定 Engine の snapshot の `status`（host の `hold_reason`）の文。
 * それ以外の status は null（今のラベルのまま）。
 */
export function heldEngineStatusText(
  status: string,
  locale: DisplayLocale = "ja",
): string | null {
  switch (status) {
    case "switchPending":
    case "pendingUnverified":
      return alarmOverrideText("pending", locale);
    case "alarmServerJudging":
      return alarmOverrideText("judging", locale);
    case "alarmServer":
      return m.alarm_held_server({}, { locale });
    default:
      return null;
  }
}

/** 「確かめ直す」の答えの文（今の扱いをそのまま言う）。 */
export function gateRecheckAnswerText(status: ProvisionalGateStatus): string {
  const view = provisionalGateView(status);
  if (view) return `確かめ直しました: ${view.heading}`;
  switch (status.gate) {
    case "running":
      return "確かめ直しました: 警報サーバーに未適用のため、暫定 Engine で判定しています。";
    case "alarmServer":
      // 警報の元の選択であって、今回の確かめの成功ではない（#552 オーナー）。
      return "確かめ直しました: 警報の元は警報サーバーです。";
    default:
      return "確かめ直しました: 警報サーバーの設定が無いため、暫定 Engine で判定しています。";
  }
}

export function gateRecheckErrorText(error: unknown): string {
  return `確かめ直せませんでした（${errorCode(error) || String(error)}）。`;
}

function errorCode(error: unknown): string {
  if (typeof error === "object" && error && "code" in error)
    return String((error as { code: unknown }).code);
  return typeof error === "string" ? error : "";
}

/**
 * 「警報の元」を `alarmServer` へ切り替えて断られたときの文（§7 ②）。
 * ほかの符号は null（呼ぶ側の今の文）。
 */
export function alarmSourceSwitchRefusalText(error: unknown): string | null {
  if (errorCode(error) !== "provisional_unacked_remain") return null;
  const count =
    typeof error === "object" && error && "unackedCount" in error
      ? (error as { unackedCount: unknown }).unackedCount
      : null;
  return typeof count === "number"
    ? `暫定 Engine に未確認の警報が ${count} 件残っているため切り替えられません。確認してから、もう一度切り替えてください。`
    : "暫定 Engine に未確認の警報が残っているか数えられないため切り替えられません。確認してから、もう一度切り替えてください。";
}

/** 「暫定に戻す」が断られたときの文（§7 ③）。ほかの符号は null。 */
export function alarmSourceRevertRefusalText(error: unknown): string | null {
  if (errorCode(error) !== "provisional_revert_unconfirmed") return null;
  return "警報サーバーに定義が未適用だと確かめられなかったため、暫定に戻していません（戻すと二重に判定するおそれがあります）。切替保留のままです。警報サーバーへの適用か、確かめ直しの後にもう一度押してください。";
}

/** 端末の host の gate の口。 */
export interface ProvisionalGatePort {
  /** 今の扱い（`server_alarm_snapshot.gate`、確かめはしない）。古い host は null。 */
  current(): Promise<ProvisionalGateStatus | null>;
  subscribe(
    change: (status: ProvisionalGateStatus | null) => void,
  ): Promise<() => void>;
  /**
   * 今すぐ確かめ直し、その答え（`server_alarm_gate_recheck`）。無い口（共有の端末の
   * 届いた扱い）では「確かめ直す」を出さない。
   */
  recheck?(): Promise<ProvisionalGateStatus>;
}

export function provisionalGatePort(
  invoke: ServerFeedInvoke,
  listen: ServerFeedListen,
): ProvisionalGatePort {
  return {
    current: async () =>
      ((await invoke("server_alarm_snapshot")) as ServerAlarmSnapshot).gate ??
      null,
    subscribe: (change) =>
      listen<ProvisionalGateStatus>("server_alarm_gate", (event) =>
        change(event.payload),
      ),
    recheck: async () =>
      (await invoke("server_alarm_gate_recheck")) as ProvisionalGateStatus,
  };
}

/**
 * 共有の端末の口（#480 P6b-5c）: server が写しの状態で届けた server の PC の扱い
 * （`server_alarm_snapshot.status.provisionalGate`・event
 * `server_alarm_delivered_gate`）。読むだけで、確かめ直しは無い（server の PC の操作）。
 */
export function deliveredGatePort(
  invoke: ServerFeedInvoke,
  listen: ServerFeedListen,
): ProvisionalGatePort {
  return {
    current: async () =>
      ((await invoke("server_alarm_snapshot")) as ServerAlarmSnapshot).status
        ?.provisionalGate ?? null,
    subscribe: (change) =>
      listen<ProvisionalGateStatus | null>(
        "server_alarm_delivered_gate",
        (event) => change(event.payload ?? null),
      ),
  };
}

/**
 * gate を見張り、変わるたびに `set` へ渡す。戻り値で止める。購読を張ってから今の値を
 * 読むので、その間の変化を取りこぼさない（知らせが先なら読んだ値で上書きしない）。
 * 口が無い・読めない host では何も渡さない。
 */
export function followProvisionalGate(
  port: ProvisionalGatePort,
  set: (status: ProvisionalGateStatus | null) => void,
): () => void {
  let disposed = false;
  let off: (() => void) | undefined;
  let changed = false;
  void port
    .subscribe((status) => {
      changed = true;
      if (!disposed) set(status);
    })
    .then(
      async (unlisten) => {
        if (disposed) return unlisten();
        off = unlisten;
        const now = await port.current().catch(() => null);
        if (!disposed && !changed && now) set(now);
      },
      () => {},
    );
  return () => {
    disposed = true;
    off?.();
  };
}

/**
 * 「確かめ直す」。押している間は押せない。答えは、押した後に知らせ（event）が
 * 届いていればそちらが新しいので扱いには使わず、文だけ出す。`reset` の後に届いた
 * 答えは何も出さない（窓を閉じた・接続が替わった）。
 */
export function createGateRecheck(options: {
  port: () => ProvisionalGatePort | undefined;
  /** 答えを扱いとして取り込む。 */
  adopt: (status: ProvisionalGateStatus) => void;
  shown: (state: {
    busy: boolean;
    text: string | null;
    failed: boolean;
  }) => void;
}) {
  let generation = 0;
  let busy = false;
  let heard = 0;
  let latest: ProvisionalGateStatus | null = null;
  return {
    /** event で扱いが変わった（答えより新しいかもしれない）。 */
    heard(status: ProvisionalGateStatus | null) {
      heard += 1;
      latest = status;
      // 確かめ直しが済んだ後に扱いが変わった: 前の結果の文は今の扱いと食い違い
      // うるので消す（押している間は答えの側が最新の扱いから文を作る、#552 オーナー）。
      if (!busy) options.shown({ busy: false, text: null, failed: false });
    },
    async run(): Promise<void> {
      const port = options.port();
      if (busy || !port?.recheck) return;
      busy = true;
      const mine = ++generation;
      const heardAtStart = heard;
      options.shown({ busy: true, text: null, failed: false });
      try {
        const status = await port.recheck();
        if (mine !== generation) return;
        // 押した後に知らせが届いていれば、扱いはそれに任せる（host は答える前に
        // 同じ扱いを知らせるので、答えのほうが古いことがある）。
        // 古い答えは文にも使わず、取り込んだ最新の扱い（届いた知らせ）から文を
        // 作る。扱いと文を食い違わせない（#552 オーナー）。
        const fresh = heard === heardAtStart;
        if (fresh) options.adopt(status);
        options.shown({
          busy: false,
          text: gateRecheckAnswerText(fresh || !latest ? status : latest),
          failed: false,
        });
      } catch (error) {
        if (mine !== generation) return;
        options.shown({
          busy: false,
          text: gateRecheckErrorText(error),
          failed: true,
        });
      } finally {
        if (mine === generation) busy = false;
      }
    },
    reset() {
      generation += 1;
      busy = false;
      options.shown({ busy: false, text: null, failed: false });
    },
  };
}
