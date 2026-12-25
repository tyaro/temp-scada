import { untrack } from "svelte";
import type { AlarmSnapshot } from "../alarm-mirror";
import {
  alarmAckResultText,
  alarmAckTargets,
  type AlarmAckSelection,
  type AlarmListCurrent,
  type AlarmListRow,
} from "../alarm-list";
import { alarmAckStep, alarmErrorCode } from "../alarm-server-session";
import type { DisplayLocale } from "../localization.svelte";
import {
  ProjectFileError,
  type AlarmAckResult,
  type AlarmFeed,
} from "../project-file-service";
import type { AlarmSessionView } from "./alarm-session-view.svelte";

/** 最後の ACK の結果（condition id ごと。送った時の名前を持つ）。 */
export type AlarmAckResults = ReadonlyMap<
  string,
  {
    name: string;
    nameLang: DisplayLocale | "";
    result: AlarmAckResult["result"];
  }
>;

export function alarmReasonOf(error: unknown): string {
  if (error instanceof ProjectFileError) return error.reason;
  if (error instanceof Error) return error.message;
  return String(error);
}

/**
 * 「現在」の行の選択と ACK（§6 見ている回を指す）。アラーム一覧の窓と、画面に置く
 * 一覧が同じ規則で使う。部品の初期化中に呼ぶ（`$effect` を持つ）。
 * 仕様: docs/design/graphics/alarm-list.md の「ACK」。
 */
export function createAlarmAck(options: {
  open: () => boolean;
  feed: () => AlarmFeed | undefined;
  snapshot: () => AlarmSnapshot | null;
  /** 表示中の行。ここに無い行は送らない。 */
  current: () => AlarmListCurrent;
  /** 行に言語が無いときの、原文の言語。 */
  currentLang: () => DisplayLocale | "";
  sessionView: AlarmSessionView;
  allowScadaAck: () => boolean;
  ackGeneration: () => number | undefined;
  /** ACK の後に snapshot を取り直させる（「別の回」を最新にする）。 */
  onrefresh: () => void;
  /** 表示中の行が今の feed から取ったもので、この場所から送ってよい。 */
  ready: () => boolean;
  /**
   * 選択と結果が同じ相手のものかを見分ける印（利用者など）。変われば選択・結果・理由と
   * ログインの小窓を捨て、応答を待っている ACK の結果も出さない。
   */
  scope?: () => unknown;
}) {
  const { sessionView } = options;
  /** 選んだ行の回。表示中の回と違えば選んでいない扱い（§6 見ている回を指す）。 */
  let selected = $state.raw<AlarmAckSelection>(new Map());
  let acking = $state(false);
  let results = $state.raw<AlarmAckResults>(new Map());
  /** 要求ごと断られた ACK の理由。`server` は警報サーバーの code。 */
  let issue = $state.raw<{ server: boolean; reason: string } | null>(null);
  let loginOpen = $state(false);
  /**
   * ログインの小窓を開いたときの写しの接続。パスワードはこの接続の警報サーバーにだけ
   * 送る（接続が変われば小窓を閉じる。#548 Codex）。
   */
  let loginConnection = $state<string | null>(null);

  const feed = $derived(options.feed());
  const snapshot = $derived(options.snapshot());
  const current = $derived(options.current());
  const ackGeneration = $derived(options.ackGeneration());
  const sessionPort = $derived(feed?.alarmSession);
  const session = $derived(sessionView.session);
  const scadaAck = $derived(snapshot?.server?.scadaAck === true);
  const step = $derived(
    scadaAck &&
      (!options.allowScadaAck() || (ackGeneration !== undefined && !!session))
      ? "denied"
      : scadaAck && !session
        ? "send"
        : alarmAckStep(sessionPort, session),
  );
  const canAck = $derived(
    options.ready() &&
      current.canAck &&
      !!feed?.ack &&
      !acking &&
      step !== "denied",
  );
  const selectedTargets = $derived(alarmAckTargets(current.rows, selected));
  const allTargets = $derived(alarmAckTargets(current.rows));
  /** 表示中の snapshot の警報サーバーの接続の id（#548 オーナー）。 */
  const shownConnection = $derived(snapshot?.server?.connectionId ?? null);

  $effect(() => {
    if (step === "denied" || (scadaAck && ackGeneration !== undefined)) {
      loginOpen = false;
      loginConnection = null;
      selected = new Map();
    }
  });

  // 開くたびに前の選択・結果を捨てる。
  $effect(() => {
    if (!options.open()) return;
    selected = new Map();
    results = new Map();
    issue = null;
  });

  /**
   * 相手（feed・`scope`・接続）が変わるたびに増える番号。送ったときと違えば応答を出さない。
   * 値の比較だけでは、待つ間に A → B → A と戻ったときに古い応答を採ってしまう。
   */
  let epoch = 0;
  const scope = $derived(options.scope?.());
  let selectedScope = untrack(() => scope);
  let selectedFeed = untrack(() => feed);
  $effect(() => {
    if (scope === selectedScope && feed === selectedFeed) return;
    selectedScope = scope;
    selectedFeed = feed;
    epoch += 1;
    selected = new Map();
    results = new Map();
    issue = null;
    loginOpen = false;
    loginConnection = null;
  });

  let selectedConnection: string | null = null;
  // 新しい接続の写しが見えたら、古い表示で選んだ回・結果を捨てる（新しい接続へ送らない）。
  // 開いているログインの小窓も閉じ、入れたパスワードを捨てる（#548 Codex）。
  $effect(() => {
    const id = shownConnection;
    if (id === selectedConnection) return;
    selectedConnection = id;
    epoch += 1;
    selected = new Map();
    results = new Map();
    // 古い接続への ACK の誤りも、新しい接続の画面に残さない（#548 オーナー）。
    issue = null;
    untrack(() => {
      if (!loginOpen || loginConnection === id) return;
      loginOpen = false;
      loginConnection = null;
    });
  });

  // 通信断の前に選んだ回は、同じ接続で復旧しても選び直す。
  $effect(() => {
    if (snapshot?.server?.current === false) selected = new Map();
  });

  function toggle(row: AlarmListRow, checked: boolean) {
    const next = new Map(selected);
    if (checked && row.occurrence !== null)
      next.set(row.conditionId, {
        occurrence: row.occurrence,
        recurrence: row.recurrence,
      });
    else next.delete(row.conditionId);
    selected = next;
  }

  function openLogin() {
    if (!shownConnection) {
      // どの警報サーバーへ送るか分からないときは、パスワードを聞かない。
      issue = { server: true, reason: "alarm_not_configured" };
      return;
    }
    loginConnection = shownConnection;
    loginOpen = true;
  }

  /** 出している結果と理由を閉じる。 */
  function dismiss() {
    results = new Map();
    issue = null;
  }

  /** 小窓を閉じる。ログインしてもしなくても写しを取り直し、ACK は送らない。 */
  function closeLogin() {
    loginOpen = false;
    loginConnection = null;
    options.onrefresh();
  }

  async function send(all: boolean) {
    const items = all ? allTargets : selectedTargets;
    if (!feed?.ack || !items.length || !canAck) return;
    if (step === "login") {
      // ログインの後も ACK は送らない。閉じたら取り直し、もう一度押してもらう。
      issue = null;
      openLogin();
      return;
    }
    const shown = new Map(
      current.rows.map((row) => [row.conditionId, row] as const),
    );
    acking = true;
    const sessionAtAck = sessionView.ticket();
    // 送ったときの表示中の接続。応答を待つ間に替わったら、結果も誤りも出さない
    // （条件 ID だけの結果を、別の警報サーバーの行の横に出さない。#548 Codex）。
    const connectionAtAck = shownConnection;
    const scopeAtAck = scope;
    const feedAtAck = feed;
    const epochAtAck = epoch;
    const stillShown = () =>
      epoch === epochAtAck &&
      shownConnection === connectionAtAck &&
      scope === scopeAtAck &&
      feed === feedAtAck;
    issue = null;
    try {
      // 行を出した snapshot の接続と、画面が見ていたログインで送る（#548 オーナー）。
      const answer = await feed.ack(
        items,
        sessionPort
          ? {
              connectionId: connectionAtAck,
              sessionGeneration: session?.generation ?? null,
              ...(scadaAck && !session
                ? {
                    desktopActor:
                      ackGeneration === undefined
                        ? ("viewer" as const)
                        : { account: ackGeneration },
                  }
                : {}),
            }
          : undefined,
      );
      if (!stillShown()) return;
      results = new Map(
        answer
          .map(
            (row) =>
              [
                row.conditionId,
                {
                  name: shown.get(row.conditionId)?.name ?? row.conditionId,
                  nameLang:
                    shown.get(row.conditionId)?.nameLang ??
                    options.currentLang(),
                  result: row.result,
                },
              ] as const,
          )
          // 警報サーバーの受理は文を出さず、写しの変化で示す（§6.2）。
          .filter(([, { result }]) => alarmAckResultText(result) !== ""),
      );
      selected = new Map();
    } catch (error) {
      if (!stillShown()) return;
      if (sessionPort) {
        const code = alarmErrorCode(error);
        // 切れた・接続が変わったログインは host が捨てた。送れなかった ACK も捨てる。
        if (
          code === "alarm_session_expired" ||
          code === "alarm_connection_changed"
        ) {
          // 待つ間に新しいログインが知らされていれば、それを残す。
          sessionView.clearAt(sessionAtAck);
        }
        if (code === "alarm_session_changed") {
          // 画面の知らないログインに替わっていた。選択を捨て、今のログインを読み直す。
          selected = new Map();
          await sessionView.read();
          // 読み直しを待つ間に接続が替わったら、古い接続の誤りを出さない。
          if (!stillShown()) return;
        }
        issue = { server: true, reason: code };
      } else issue = { server: false, reason: alarmReasonOf(error) };
    } finally {
      acking = false;
      // 受理で消えた行・「別の回」の行を最新の snapshot で出し直す。
      options.onrefresh();
    }
  }

  return {
    get selected() {
      return selected;
    },
    get acking() {
      return acking;
    },
    get results() {
      return results;
    },
    get issue() {
      return issue;
    },
    get step() {
      return step;
    },
    get canAck() {
      return canAck;
    },
    get selectedTargets() {
      return selectedTargets;
    },
    get allTargets() {
      return allTargets;
    },
    get shownConnection() {
      return shownConnection;
    },
    get loginOpen() {
      return loginOpen;
    },
    get loginConnection() {
      return loginConnection;
    },
    toggle,
    dismiss,
    openLogin,
    closeLogin,
    send,
  };
}
