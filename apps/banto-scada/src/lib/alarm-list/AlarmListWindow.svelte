<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import AlarmServerLogin from "./AlarmServerLogin.svelte";
  import ProvisionalGateNotice from "../ProvisionalGateNotice.svelte";
  import type { ProvisionalGateState } from "../provisional-gate-state.svelte";
  import { GATE_TEXTS } from "../provisional-gate";
  import { silenceNoteText, type SilenceNote } from "./silence";
  import * as m from "../paraglide/messages.js";
  import { trackAlarmSession } from "./alarm-session-view.svelte";
  import type { AlarmSnapshot } from "../alarm-mirror";
  import type { DisplayLocale } from "../localization.svelte";
  import {
    ALARM_EVENT_KINDS,
    ALARM_HISTORY_PAGE,
    alarmAckRefusalText,
    alarmAckResultText,
    alarmAckTargets,
    alarmBuzzerText,
    alarmHistoryQuery,
    alarmHistoryReplacedText,
    alarmHistoryRow,
    alarmListCurrent,
    alarmMissedText,
    alarmEventKindText,
    alarmHistoryIssueText,
    type AlarmHistoryContext,
    type AlarmHistoryIssue,
    type AlarmHistoryReplaced,
    alarmRowSelected,
    type AlarmAckSelection,
    type AlarmListFilter,
    type AlarmListRow,
  } from "../alarm-list";
  import {
    alarmSettingsEntryReason,
    alarmSoundFallbackNotice,
  } from "../alarm-settings";
  import {
    ProjectFileError,
    type AlarmAckResult,
    type AlarmEventRead,
    type AlarmFeed,
  } from "../project-file-service";
  import {
    alarmAckStep,
    alarmErrorCode,
    alarmServerAckRefusalText,
    alarmSessionText,
  } from "../alarm-server-session";

  /**
   * アラーム一覧の窓（「現在」と「履歴」）。運転表示の間はその中に描く。
   * 仕様: docs/design/graphics/alarm-list.md、docs/design/runtime/alarm-stage3-design.md §6・§7。
   * 表示と ACK は Engine の状態を読むだけで、PLC には書かない。
   */
  let {
    open,
    snapshot,
    feed,
    readError = null,
    missed = null,
    ondismissmissed,
    projectId,
    projectRevision,
    onclose,
    onrefresh,
    focusFallback,
    onopensettings,
    onstopbuzzer,
    gate,
    sharedProvisional = false,
    allowScadaAck = false,
    ackGeneration,
    locale = null,
    originalLocale = "ja",
  }: {
    open: boolean;
    snapshot: AlarmSnapshot | null;
    feed?: AlarmFeed;
    readError?: string | null;
    /** この端末の取りこぼしの間（#480 P6b-2c）。消すか履歴を開くまで出す。 */
    missed?: { readonly fromMs: number; readonly toMs: number } | null;
    ondismissmissed?: () => void;
    projectId: string;
    projectRevision: number;
    onclose: () => void;
    /** ACK の後に snapshot を取り直させる（「別の回」を最新にする）。 */
    onrefresh: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
    /** 「端末設定」（警報の端末設定の窓を開く）。host が無ければ押せない。 */
    onopensettings?: () => void;
    onstopbuzzer: (
      session: import("../alarm-server-session").AlarmServerSession | null,
    ) => Promise<SilenceNote | null>;
    /** この端末の暫定 Engine の扱いと「確かめ直す」（#480 P6b-5b）。 */
    gate?: ProvisionalGateState;
    /**
     * `provisional` の共有の端末（§5.1）: 一覧の代わりに「scada-server の PC で
     * 確認してください」と出す。
     */
    sharedProvisional?: boolean;
    allowScadaAck?: boolean;
    ackGeneration?: number;
    /**
     * 窓の言語（#607）。null なら、「現在」の警報の名前とメッセージは原文、ほかの文は
     * 日本語。
     * 履歴はいつも原文（docs/design/runtime/alarm-translation.md §5.4）。
     */
    locale?: DisplayLocale | null;
    /** Project の原文の言語。 */
    originalLocale?: DisplayLocale;
  } = $props();
  /** Project の原文の言語。開いている Project と違えば分からない（空）。 */
  const originalLangOf = (id: string | null | undefined) =>
    id === projectId ? originalLocale : ("" as const);
  /** 「現在」の原文の言語。文は適用中の定義のもの。 */
  const currentLang = $derived(originalLangOf(snapshot?.applied?.projectId));
  /** 名前の欄の id（選択欄の読み上げ名から引く。空白を含めない）。 */
  const nameId = (id: string) => `alarm-list-name-${encodeURIComponent(id)}`;
  /** 固定の文の言語。 */
  const ui = $derived<DisplayLocale>(locale ?? "ja");
  const settingsReason = $derived(alarmSettingsEntryReason(feed, ui));
  const soundNotice = $derived(
    alarmSoundFallbackNotice(snapshot?.buzzerSound, ui),
  );

  let tab = $state<"current" | "history">("current");
  let filter = $state<AlarmListFilter>("all");
  /** 選んだ行の回。表示中の回と違えば選んでいない扱い（§6 見ている回を指す）。 */
  let selected = $state.raw<AlarmAckSelection>(new Map());
  let acking = $state(false);
  /** 最後の ACK の結果（condition id ごと。送った時の名前を持つ）。 */
  let results = $state.raw<
    ReadonlyMap<
      string,
      {
        name: string;
        nameLang: DisplayLocale | "";
        result: AlarmAckResult["result"];
      }
    >
  >(new Map());
  /** 要求ごと断られた ACK の理由。`server` は警報サーバーの code。 */
  let ackIssue = $state.raw<{ server: boolean; reason: string } | null>(null);

  // 警報サーバーへのログイン（#480 P6b-3、§6）。server の写しの feed にだけある。
  const sessionPort = $derived(feed?.alarmSession);
  // 見せている間は host に数えてもらい、遅れた応答を捨てる（共通の部品）。
  const sessionView = trackAlarmSession(
    () => sessionPort,
    () => open,
  );
  const session = $derived(sessionView.session);
  let loginOpen = $state(false);
  /**
   * ログインの小窓を開いたときの写しの接続。パスワードはこの接続の警報サーバーにだけ
   * 送る（接続が変われば小窓を閉じる。#548 Codex）。
   */
  let loginConnection = $state<string | null>(null);
  const scadaAck = $derived(snapshot?.server?.scadaAck === true);
  const ackStep = $derived(
    scadaAck && (!allowScadaAck || (ackGeneration !== undefined && !!session))
      ? "denied"
      : scadaAck && !session
        ? "send"
        : alarmAckStep(sessionPort, session),
  );
  $effect(() => {
    if (ackStep === "denied" || (scadaAck && ackGeneration !== undefined)) {
      loginOpen = false;
      loginConnection = null;
      selected = new Map();
    }
  });

  function openLogin() {
    if (!shownConnection) {
      // どの警報サーバーへ送るか分からないときは、パスワードを聞かない。
      ackIssue = { server: true, reason: "alarm_not_configured" };
      return;
    }
    loginConnection = shownConnection;
    loginOpen = true;
  }

  /** 小窓を閉じる。ログインしてもしなくても写しを取り直し、ACK は送らない。 */
  function closeLogin() {
    loginOpen = false;
    loginConnection = null;
    onrefresh();
  }

  let buzzerIssue = $state<SilenceNote | null>(null);

  let historyFrom = $state(""),
    historyTo = $state(""),
    historyKind = $state("");
  /** 取った行と、そのときの今の適用（言語が替わっても文を作り直せるように持つ）。 */
  let historyReads = $state.raw<
    {
      read: AlarmEventRead;
      context: AlarmHistoryContext;
      /** 警報名の言語。別の Project の行は、原文の言語が分からない（空）。 */
      lang: DisplayLocale | "";
    }[]
  >([]);
  const historyRows = $derived(
    historyReads.map(({ read, context, lang }) => ({
      ...alarmHistoryRow(read, context, ui),
      lang,
    })),
  );
  let historyMore = $state(false);
  let historyBusy = $state(false);
  let historyIssue = $state.raw<AlarmHistoryIssue | null>(null);
  /** 続きをたどる間に警報サーバーの履歴が作り直された（§5.3）。先頭から読み直せたら
   * `reread`。次に利用者が照会するか照会先が変わるまで残す。 */
  let historyReplaced = $state<AlarmHistoryReplaced>(null);
  const historyReplacedText = $derived(
    alarmHistoryReplacedText(historyReplaced, ui),
  );
  let historyLoaded = $state(false);
  /** 表示中の行を取った照会の条件。「続きを読む」はこれを使う。 */
  let historySubmitted: { from: string; to: string; kind: string } | null =
    null;
  /**
   * 表示中の履歴の照会先（feed と監視中の Project）。host は監視中の Project の DB を
   * 照会するので、照会先が変われば行・カーソルを捨て、古い照会の応答も採らない。
   */
  // 同じ Project を開き直しても閉じていた間の警報を先頭から取り直す。
  // 閉じる前の照会が遅れて戻っても次の窓に行・カーソルを渡さない。
  let historyWindow = $state.raw(Symbol());
  $effect(() => {
    if (!open) {
      historyWindow = Symbol();
      historyIssue = null;
    }
  });
  // 同じ Project でも接続先・Hub が替われば別の照会。通常の配信では
  // 同じ値を保ち、A → B → A と戻っても最初の A の応答は受け取らない。
  const historyProject = $derived(snapshot?.monitored?.projectId ?? null);
  const historyHub = $derived(snapshot?.server?.hubId ?? null);
  const historyConnection = $derived(snapshot?.server?.connectionId ?? null);
  const currentOwner = $derived({
    window: historyWindow,
    feed,
    projectId: historyProject,
    hubId: historyHub,
    connectionId: historyConnection,
  });
  type HistoryOwner = typeof currentOwner;
  let historyOwner: HistoryOwner | null = null;
  // 照会先が変わったら表示中の行・カーソルを捨てる（取り直しは下の effect）。
  $effect(() => {
    const owner = currentOwner;
    if (historyOwner === owner) return;
    historyIssue = null;
    historyReads = [];
    historyMore = false;
    historyLoaded = false;
    historySubmitted = null;
    historyOwner = null;
    historyReplaced = null;
  });
  /** 自動で照会した照会先。照会先ごとに 1 回だけ自動で照会する（失敗で繰り返さない）。 */
  let historyAutoOwner: HistoryOwner | null = null;
  // 「履歴」タブを開いていて、まだ行の無い照会先なら照会する。前の照会先の照会が
  // 終わるのを待ってから始める（historyBusy が下りると再評価される）。窓を閉じて
  // いる間に照会先が変わった場合も、履歴タブのまま開き直したときに照会する。
  $effect(() => {
    const owner = currentOwner;
    if (!open || tab !== "history" || historyLoaded || historyBusy) return;
    if (historyAutoOwner === owner) return;
    historyAutoOwner = owner;
    untrack(() => void loadHistory(false));
  });

  const current = $derived(
    alarmListCurrent(
      snapshot,
      { feed: !!feed, readError, projectId, projectRevision, locale },
      filter,
    ),
  );
  const canAck = $derived(
    current.canAck && !!feed?.ack && !acking && ackStep !== "denied",
  );
  const selectedTargets = $derived(alarmAckTargets(current.rows, selected));
  const allTargets = $derived(alarmAckTargets(current.rows));

  // 開くたびに前の選択・結果を捨てる。
  $effect(() => {
    if (!open) return;
    selected = new Map();
    results = new Map();
    ackIssue = null;
  });

  /** 表示中の snapshot の警報サーバーの接続の id（#548 オーナー）。 */
  const shownConnection = $derived(snapshot?.server?.connectionId ?? null);
  let selectedConnection: string | null = null;
  // 新しい接続の写しが見えたら、古い表示で選んだ回・結果を捨てる（新しい接続へ送らない）。
  // 開いているログインの小窓も閉じ、入れたパスワードを捨てる（#548 Codex）。
  $effect(() => {
    const id = shownConnection;
    if (id === selectedConnection) return;
    selectedConnection = id;
    selected = new Map();
    results = new Map();
    // 古い接続への ACK の誤りも、新しい接続の画面に残さない（#548 オーナー）。
    ackIssue = null;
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

  function reasonOf(error: unknown): string {
    if (error instanceof ProjectFileError) return error.reason;
    if (error instanceof Error) return error.message;
    return String(error);
  }

  async function ack(all: boolean) {
    const items = all ? allTargets : selectedTargets;
    if (!feed?.ack || !items.length || !canAck) return;
    if (ackStep === "login") {
      // ログインの後も ACK は送らない。閉じたら取り直し、もう一度押してもらう。
      ackIssue = null;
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
    const stillShown = () => shownConnection === connectionAtAck;
    ackIssue = null;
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
                  nameLang: shown.get(row.conditionId)?.nameLang ?? currentLang,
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
        ackIssue = { server: true, reason: code };
      } else ackIssue = { server: false, reason: reasonOf(error) };
    } finally {
      acking = false;
      // 受理で消えた行・「別の回」の行を最新の snapshot で出し直す。
      onrefresh();
    }
  }

  async function loadHistory(
    more: boolean,
    again: { from: string; to: string; kind: string } | null = null,
  ) {
    if (!feed?.history || historyBusy) return;
    const before = more ? (historyReads.at(-1)?.read.seq ?? null) : null;
    // 続きと取り直しは最後に照会した条件で取る（入力欄を変えただけでは別の照会と混ぜない）。
    const filters =
      again ??
      (more && historySubmitted
        ? historySubmitted
        : { from: historyFrom, to: historyTo, kind: historyKind });
    const built = alarmHistoryQuery(filters, before);
    if ("issue" in built) {
      historyIssue = built.issue;
      return;
    }
    // 続きは同じ照会先でだけ取る（ほかの Project の DB へカーソルを送らない）。
    const owner = currentOwner;
    if (more && historyOwner !== owner) return;
    historyBusy = true;
    historyIssue = null;
    // 利用者の照会・続きでは案内を下ろす（取り直しの照会では残す）。
    if (!again) historyReplaced = null;
    let restart: typeof filters | null = null;
    try {
      const answer = await feed.history(built.query);
      // 照会の間に照会先が変わったら、応答は採らない（新しい照会先で取り直す）。
      if (owner !== currentOwner) return;
      // 照会先が変わる前に取った行の続きは、捨てた行には足さない。
      if (more && historyOwner !== owner) return;
      // scada-server の行は、今の適用と同じ Project の行だけ今の名前で引く（§5.3）。
      const context = {
        projectId: snapshot?.applied?.projectId ?? null,
        displays: snapshot?.applied?.displays,
      };
      const rows = answer.map((read) => ({
        read,
        context,
        // この端末の Engine の行は、監視中の Project の記録から読んだもの。
        lang: originalLangOf(
          read.projectId === undefined ? owner.projectId : read.projectId,
        ),
      }));
      if (again && historyReplaced === "reading") historyReplaced = "reread";
      historyReads = more ? [...historyReads, ...rows] : rows;
      historySubmitted = filters;
      historyOwner = owner;
      historyMore = answer.length >= ALARM_HISTORY_PAGE;
      historyLoaded = true;
    } catch (error) {
      if (owner === currentOwner) {
        if (
          more &&
          (error as { code?: unknown })?.code === "alarm_history_changed"
        ) {
          // 履歴が作り直された。古い行に続きをつながず、先頭から取り直す。
          historyReads = [];
          historyMore = false;
          historyLoaded = false;
          restart = filters;
          historyReplaced = "reading";
        } else {
          historyIssue = { failed: reasonOf(error) };
        }
      }
    } finally {
      historyBusy = false;
    }
    if (restart) await loadHistory(false, restart);
  }

  /** 消音と任意の ACK に、画面が表示中の確認者を使う。 */
  async function silenceBuzzer() {
    if (!feed?.silenceBuzzer) return;
    buzzerIssue = null;
    buzzerIssue = await onstopbuzzer(session);
  }

  function showTab(next: "current" | "history") {
    tab = next;
    // 履歴を開いたら取りこぼしの案内は役目を終える（オーナーの依頼）。
    if (next === "history" && missed) ondismissmissed?.();
  }

  /**
   * 取りこぼした間の履歴を開く。間はこの端末の時計で、履歴の時刻は警報サーバーの時計
   * なので、時計のずれで漏らさないよう期間で絞らず新しい順に照会する（#547 オーナー）。
   */
  function showMissedHistory() {
    // 照会の最中は押せない（条件だけ変えて案内を消し、照会されないのを防ぐ。#547 Codex）。
    if (!missed || historyBusy) return;
    historyFrom = "";
    historyTo = "";
    historyKind = "";
    showTab("history");
    void loadHistory(false);
  }
  function tabKey(event: KeyboardEvent) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const next = tab === "current" ? "history" : "current";
    showTab(
      event.key === "Home" ? "current" : event.key === "End" ? "history" : next,
    );
    (event.currentTarget as HTMLElement)
      .querySelector<HTMLButtonElement>('[aria-selected="true"]')
      ?.focus();
  }
</script>

<div class="language" lang={ui}>
  <Modal
    {open}
    title={m.operator_alarms({}, { locale: ui })}
    width="1100px"
    messages={{ overlayClose: () => m.ui_overlay_close({}, { locale: ui }) }}
    {onclose}
    {focusFallback}
  >
    <div class="alarm-list" data-alarm-list>
      <div class="toolbar buzzer">
        <span role="status" data-alarm-buzzer
          >{alarmBuzzerText(snapshot, !!feed?.silenceBuzzer, ui)}</span
        >
        <button
          type="button"
          disabled={!feed?.silenceBuzzer}
          onclick={silenceBuzzer}
          >{m.alarm_list_silence({}, { locale: ui })}</button
        >
        <button
          type="button"
          class="settings"
          disabled={!!settingsReason || !onopensettings}
          title={settingsReason ?? undefined}
          onclick={() => onopensettings?.()}
          >{m.alarm_list_settings({}, { locale: ui })}</button
        >
        {#if settingsReason}<span class="settings-reason">{settingsReason}</span
          >{/if}
      </div>
      {#if sessionPort && session}
        <div class="toolbar session" data-alarm-session>
          {#if scadaAck && ackGeneration !== undefined}
            <span role="status"
              >{m.alarm_session_logout_first({}, { locale: ui })}</span
            >
          {:else}
            <span role="status"
              >{session.viewer
                ? m.alarm_session_viewer({}, { locale: ui })
                : snapshot?.server?.scadaAck && session.canAck
                  ? m.alarm_session_scada(
                      { user: session.username },
                      { locale: ui },
                    )
                  : alarmSessionText(session, ui)}</span
            >
          {/if}
          <button
            type="button"
            disabled={sessionView.logoutBusy}
            onclick={() => sessionView.logout()}
            >{m.alarm_session_logout({}, { locale: ui })}</button
          >
        </div>
      {:else if scadaAck && allowScadaAck && ackGeneration === undefined}
        <div class="toolbar session" data-ack-terminal>
          <span>{m.alarm_session_terminal({}, { locale: ui })}</span>
          {#if !snapshot?.server?.embedded}
            <button
              type="button"
              onclick={openLogin}
              disabled={acking || !shownConnection}
              >{m.alarm_session_personal({}, { locale: ui })}</button
            >
          {/if}
        </div>
      {/if}
      {#if soundNotice}<p
          class="notice"
          role="status"
          data-alarm-sound-fallback
        >
          {soundNotice}
        </p>{/if}
      {#if buzzerIssue}<p class="notice" role="alert">
          {silenceNoteText(buzzerIssue, ui)}
        </p>{/if}
      {#if missed}
        <div class="notice missed" role="status" data-alarm-missed>
          <span>{alarmMissedText(missed, ui)}</span>
          <button
            type="button"
            disabled={historyBusy}
            title={historyBusy
              ? m.alarm_missed_busy({}, { locale: ui })
              : undefined}
            onclick={showMissedHistory}
            >{m.alarm_missed_open({}, { locale: ui })}</button
          >
          <button type="button" onclick={() => ondismissmissed?.()}
            >{m.bar_close({}, { locale: ui })}</button
          >
        </div>
      {/if}
      {#if gate}<ProvisionalGateNotice {gate} locale={ui} />{/if}
      <div
        role="tablist"
        aria-label={m.alarm_list_tabs({}, { locale: ui })}
        tabindex="-1"
        onkeydown={tabKey}
      >
        <button
          type="button"
          role="tab"
          id="alarm-list-tab-current"
          aria-controls="alarm-list-panel-current"
          aria-selected={tab === "current"}
          tabindex={tab === "current" ? 0 : -1}
          onclick={() => showTab("current")}
          >{m.alarm_list_current({}, { locale: ui })}</button
        >
        <button
          type="button"
          role="tab"
          id="alarm-list-tab-history"
          aria-controls="alarm-list-panel-history"
          aria-selected={tab === "history"}
          tabindex={tab === "history" ? 0 : -1}
          onclick={() => showTab("history")}
          >{m.alarm_list_history({}, { locale: ui })}</button
        >
      </div>

      <div
        role="tabpanel"
        id="alarm-list-panel-current"
        aria-labelledby="alarm-list-tab-current"
        hidden={tab !== "current"}
      >
        {#if sharedProvisional}
          <p class="notice" role="status" data-alarm-shared-provisional>
            {GATE_TEXTS[ui].sharedProvisional}
          </p>
        {:else}
          {#each current.notices as notice (notice)}
            <p class="notice" role="status" data-alarm-list-notice>{notice}</p>
          {/each}
          <div class="toolbar">
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_list_filter({}, { locale: ui })}</span
              ><select
                class="banto-field-control"
                aria-label={m.alarm_list_filter_label({}, { locale: ui })}
                bind:value={filter}
                ><option value="all"
                  >{m.alarm_list_all({}, { locale: ui })}</option
                ><option value="unavailable"
                  >{m.alarm_list_only_unavailable({}, { locale: ui })}</option
                ></select
              ></label
            >
            {#if ackStep !== "denied"}
              <button
                type="button"
                disabled={!canAck || !selectedTargets.length}
                onclick={() => ack(false)}
                >{m.alarm_list_ack_selected({}, { locale: ui })}</button
              >
              <button
                type="button"
                disabled={!canAck || !allTargets.length}
                onclick={() => ack(true)}
                >{m.alarm_list_ack_all({}, { locale: ui })}</button
              >
            {:else}
              <span data-alarm-ack-denied
                >{m.alarm_list_ack_denied({}, { locale: ui })}</span
              >
            {/if}
          </div>
          {#if ackIssue}<p class="notice" role="alert">
              {ackIssue.server
                ? alarmServerAckRefusalText(ackIssue.reason, ui)
                : alarmAckRefusalText(ackIssue.reason, ui)}
            </p>{/if}
          {#if results.size}
            <ul
              class="results"
              aria-label={m.alarm_list_ack_results({}, { locale: ui })}
              data-alarm-ack-results
            >
              {#each [...results] as [id, { name, nameLang, result }] (id)}
                <li data-ack-result={result.kind}>
                  <span lang={nameLang}>{name}</span>: {alarmAckResultText(
                    result,
                    ui,
                  )}
                </li>
              {/each}
            </ul>
          {/if}
          <!-- 選択欄の読み上げ名は、この操作の語と名前の欄をつなぐ（言語が別々）。 -->
          <span id="alarm-list-select-row" hidden
            >{m.alarm_list_select_row({}, { locale: ui })}</span
          >
          <div class="table-wrap">
            <table aria-label={m.alarm_list_current_table({}, { locale: ui })}>
              <thead>
                <tr>
                  <th scope="col"
                    ><span class="sr-only"
                      >{m.alarm_list_select({}, { locale: ui })}</span
                    ></th
                  >
                  <th scope="col">{m.alarm_list_state({}, { locale: ui })}</th>
                  <th scope="col"
                    >{m.alarm_list_severity({}, { locale: ui })}</th
                  >
                  <th scope="col"
                    >{m.alarm_list_occurred({}, { locale: ui })}</th
                  >
                  <th scope="col">{m.alarm_list_name({}, { locale: ui })}</th>
                  <th scope="col">{m.alarm_list_limit({}, { locale: ui })}</th>
                  <th scope="col">{m.alarm_list_message({}, { locale: ui })}</th
                  >
                  <th scope="col"
                    >{m.alarm_list_unavailable({}, { locale: ui })}</th
                  >
                  <th scope="col"
                    >{m.alarm_list_ack_results({}, { locale: ui })}</th
                  >
                </tr>
              </thead>
              <tbody>
                {#if current.engineRow}
                  <tr class="engine" data-alarm-engine-row>
                    <td></td>
                    <td colspan="8">{current.engineRow}</td>
                  </tr>
                {/if}
                {#each current.rows as row (row.conditionId)}
                  <tr
                    data-alarm-row={row.conditionId}
                    data-alarm-state={row.state}
                    class:unacked={row.unacked}
                  >
                    <td
                      ><input
                        type="checkbox"
                        aria-labelledby={ui === "en"
                          ? `alarm-list-select-row ${nameId(row.conditionId)}`
                          : `${nameId(row.conditionId)} alarm-list-select-row`}
                        disabled={!row.unacked || !canAck}
                        checked={alarmRowSelected(row, selected)}
                        onchange={(event) =>
                          toggle(row, event.currentTarget.checked)}
                      /></td
                    >
                    <td class="state">{row.stateText}</td>
                    <td>{row.severityText}</td>
                    <td>{row.time}</td>
                    <td
                      class="text"
                      id={nameId(row.conditionId)}
                      lang={row.nameLang ?? currentLang}>{row.name}</td
                    >
                    <td>{row.limitLabel ?? ""}</td>
                    <td class="text" lang={row.messageLang ?? currentLang}
                      >{row.message}</td
                    >
                    <td
                      >{row.unavailableText}{#if row.changedWhileUnavailable}<span
                          class="changed-mark"
                          title={m.alarm_list_changed_title({}, { locale: ui })}
                          data-changed-while-unavailable
                          >{m.alarm_list_changed_mark({}, { locale: ui })}</span
                        >{/if}</td
                    >
                    <td data-alarm-row-result
                      >{results.has(row.conditionId)
                        ? alarmAckResultText(
                            results.get(row.conditionId)!.result,
                            ui,
                          )
                        : ""}</td
                    >
                  </tr>
                {:else}
                  {#if !current.engineRow && !current.notices.length}
                    <tr
                      ><td colspan="9"
                        >{m.alarm_list_empty({}, { locale: ui })}</td
                      ></tr
                    >
                  {/if}
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </div>

      <div
        role="tabpanel"
        id="alarm-list-panel-history"
        aria-labelledby="alarm-list-tab-history"
        hidden={tab !== "history"}
      >
        {#if !feed?.history}
          <p class="notice" role="status">
            {m.alarm_history_no_feed({}, { locale: ui })}
          </p>
        {:else}
          <form
            class="toolbar"
            onsubmit={(event) => {
              event.preventDefault();
              void loadHistory(false);
            }}
          >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_from({}, { locale: ui })}</span
              ><input
                class="banto-field-control"
                type="datetime-local"
                step="1"
                bind:value={historyFrom}
              /></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_to({}, { locale: ui })}</span
              ><input
                class="banto-field-control"
                type="datetime-local"
                step="1"
                bind:value={historyTo}
              /></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_kind({}, { locale: ui })}</span
              ><select class="banto-field-control" bind:value={historyKind}
                ><option value="">{m.alarm_list_all({}, { locale: ui })}</option
                >{#each ALARM_EVENT_KINDS as [value] (value)}<option {value}
                    >{alarmEventKindText(value, ui)}</option
                  >{/each}</select
              ></label
            >
            <button type="submit" disabled={historyBusy}
              >{m.alarm_history_search({}, { locale: ui })}</button
            >
          </form>
          {#if locale && locale !== originalLocale}
            <p class="notice" role="status" data-history-original>
              {m.alarm_history_original({}, { locale: ui })}
            </p>
          {/if}
          {#if historyReplacedText}<p
              class="notice"
              role="status"
              data-history-replaced
            >
              {historyReplacedText}
            </p>{/if}
          {#if historyIssue}<p class="notice" role="alert">
              {alarmHistoryIssueText(historyIssue, ui)}
            </p>{/if}
          <div class="table-wrap">
            <table aria-label={m.alarm_history_table({}, { locale: ui })}>
              <thead>
                <tr>
                  <th scope="col">{m.alarm_history_time({}, { locale: ui })}</th
                  >
                  <th scope="col">{m.alarm_history_kind({}, { locale: ui })}</th
                  >
                  <th scope="col">{m.alarm_history_id({}, { locale: ui })}</th>
                  <th scope="col">{m.alarm_list_name({}, { locale: ui })}</th>
                  <th scope="col">{m.alarm_list_limit({}, { locale: ui })}</th>
                  <th scope="col"
                    >{m.alarm_history_judged_limit({}, { locale: ui })}</th
                  >
                  <th scope="col"
                    >{m.alarm_history_value({}, { locale: ui })}</th
                  >
                  <th scope="col"
                    >{m.alarm_history_source_time({}, { locale: ui })}</th
                  >
                  <th scope="col">{m.alarm_list_message({}, { locale: ui })}</th
                  >
                  <th scope="col">{m.alarm_history_note({}, { locale: ui })}</th
                  >
                </tr>
              </thead>
              <tbody>
                {#each historyRows as row (row.seq)}
                  <tr data-alarm-event={row.seq}>
                    <td>{row.time}</td>
                    <td>{row.kindText}</td>
                    <td>{row.alarmId}</td>
                    <td lang={row.lang}>{row.name}</td>
                    <td>{row.limitLabel}</td>
                    <td>{row.limit}</td>
                    <td>{row.value}</td>
                    <td>{row.sourceTime}</td>
                    <td lang={row.lang}>{row.message}</td>
                    <td
                      >{#each row.noteParts as part}{#if part.recorded}<span
                            lang="">{part.text}</span
                          >{:else}{part.text}{/if}{/each}</td
                    >
                  </tr>
                {:else}
                  {#if historyLoaded}
                    <tr
                      ><td colspan="10"
                        >{m.alarm_history_empty({}, { locale: ui })}</td
                      ></tr
                    >
                  {/if}
                {/each}
              </tbody>
            </table>
          </div>
          {#if historyMore}
            <button
              type="button"
              disabled={historyBusy}
              onclick={() => loadHistory(true)}
              >{m.alarm_history_more({}, { locale: ui })}</button
            >
          {/if}
        {/if}
      </div>
    </div>
  </Modal>
</div>

<AlarmServerLogin
  open={loginOpen}
  port={sessionPort}
  connectionId={loginConnection}
  need={snapshot?.server?.scadaAck ? "scada" : "ack"}
  user={session?.viewer ? "" : (session?.username ?? "")}
  onlogin={() => sessionView.read()}
  onclose={closeLogin}
  locale={ui}
>
  {#if snapshot?.server?.scadaAck}
    {m.alarm_login_scada_note({}, { locale: ui })}
  {:else}
    {m.alarm_login_server_note({}, { locale: ui })}
  {/if}
</AlarmServerLogin>

<style>
  /* 枠は言語だけを付ける（窓は画面に固定して描かれる）。 */
  .language {
    display: contents;
  }
  .alarm-list {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
  }
  [role="tablist"] {
    display: flex;
    border-bottom: 1px solid var(--banto-border);
  }
  [role="tab"] {
    padding: 0.5rem 1rem;
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--banto-text-muted);
    font: inherit;
    cursor: pointer;
  }
  [role="tab"][aria-selected="true"] {
    color: var(--banto-primary);
    border-bottom-color: var(--banto-primary);
  }
  [role="tabpanel"] {
    display: grid;
    gap: 0.5rem;
  }
  [role="tabpanel"][hidden] {
    display: none;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 0.5rem;
  }
  .toolbar .settings {
    margin-left: auto;
  }
  .settings-reason {
    font-size: 0.85em;
    color: var(--banto-text-muted, inherit);
  }
  .toolbar.buzzer {
    align-items: center;
    justify-content: space-between;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .missed {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    align-items: center;
  }
  .missed span {
    flex: 1 1 24rem;
  }
  .changed-mark {
    margin-left: 0.4em;
    padding: 0 0.3em;
    border: 1px solid var(--banto-warning, #d97706);
    border-radius: 3px;
    font-size: 0.85em;
    white-space: nowrap;
  }
  .results {
    margin: 0;
    padding-left: 1.2rem;
  }
  .table-wrap {
    max-height: 55vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.4rem;
    text-align: left;
    white-space: nowrap;
  }
  /* 長い名前とメッセージは折り返して全文を出す。 */
  td.text {
    min-width: 8em;
    white-space: normal;
    overflow-wrap: break-word;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
  tr.unacked .state {
    font-weight: 700;
    outline: 2px solid currentColor;
    outline-offset: -3px;
  }
  tr.engine td {
    font-weight: 700;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
