<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import AlarmServerLogin from "./AlarmServerLogin.svelte";
  import ProvisionalGateNotice from "../ProvisionalGateNotice.svelte";
  import type { ProvisionalGateState } from "../provisional-gate-state.svelte";
  import { SHARED_PROVISIONAL_TEXT } from "../provisional-gate";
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
    CHANGED_WHILE_UNAVAILABLE,
    type AlarmHistoryReplaced,
    alarmRowSelected,
    type AlarmAckSelection,
    type AlarmHistoryRow,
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
    ) => Promise<string | null>;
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
     * 「現在」の警報の名前とメッセージの言語（#607 L5b-2）。null なら原文。
     * 履歴はいつも原文（docs/design/runtime/alarm-translation.md §5.4）。
     */
    locale?: DisplayLocale | null;
    /** Project の原文の言語。 */
    originalLocale?: DisplayLocale;
  } = $props();
  const settingsReason = $derived(alarmSettingsEntryReason(feed));
  const soundNotice = $derived(alarmSoundFallbackNotice(snapshot?.buzzerSound));

  let tab = $state<"current" | "history">("current");
  let filter = $state<AlarmListFilter>("all");
  /** 選んだ行の回。表示中の回と違えば選んでいない扱い（§6 見ている回を指す）。 */
  let selected = $state.raw<AlarmAckSelection>(new Map());
  let acking = $state(false);
  /** 最後の ACK の結果（condition id ごと。送った時の名前を持つ）。 */
  let results = $state.raw<
    ReadonlyMap<
      string,
      { name: string; kind: AlarmAckResult["result"]["kind"]; text: string }
    >
  >(new Map());
  let ackIssue = $state<string | null>(null);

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
      ackIssue = alarmServerAckRefusalText("alarm_not_configured");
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

  let buzzerIssue = $state<string | null>(null);

  let historyFrom = $state(""),
    historyTo = $state(""),
    historyKind = $state("");
  let historyRows = $state.raw<AlarmHistoryRow[]>([]);
  let historyMore = $state(false);
  let historyBusy = $state(false);
  let historyIssue = $state<string | null>(null);
  /** 続きをたどる間に警報サーバーの履歴が作り直された（§5.3）。先頭から読み直せたら
   * `reread`。次に利用者が照会するか照会先が変わるまで残す。 */
  let historyReplaced = $state<AlarmHistoryReplaced>(null);
  const historyReplacedText = $derived(
    alarmHistoryReplacedText(historyReplaced),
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
    historyRows = [];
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
    const names = new Map(
      current.rows.map((row) => [row.conditionId, row.name] as const),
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
                  name: names.get(row.conditionId) ?? row.conditionId,
                  kind: row.result.kind,
                  text: alarmAckResultText(row.result),
                },
              ] as const,
          )
          // 警報サーバーの受理は文を出さず、写しの変化で示す（§6.2）。
          .filter(([, result]) => result.text !== ""),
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
        ackIssue = alarmServerAckRefusalText(code);
      } else ackIssue = alarmAckRefusalText(reasonOf(error));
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
    const before = more ? (historyRows.at(-1)?.seq ?? null) : null;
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
      const rows = answer.map((read) => alarmHistoryRow(read, context));
      if (again && historyReplaced === "reading") historyReplaced = "reread";
      historyRows = more ? [...historyRows, ...rows] : rows;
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
          historyRows = [];
          historyMore = false;
          historyLoaded = false;
          restart = filters;
          historyReplaced = "reading";
        } else {
          historyIssue = `履歴を取得できません（${reasonOf(error)}）`;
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

<Modal {open} title="アラーム一覧" width="1100px" {onclose} {focusFallback}>
  <div class="alarm-list" data-alarm-list>
    <div class="toolbar buzzer">
      <span role="status" data-alarm-buzzer
        >{alarmBuzzerText(snapshot, !!feed?.silenceBuzzer)}</span
      >
      <button
        type="button"
        disabled={!feed?.silenceBuzzer}
        onclick={silenceBuzzer}>ブザー停止</button
      >
      <button
        type="button"
        class="settings"
        disabled={!!settingsReason || !onopensettings}
        title={settingsReason ?? undefined}
        onclick={() => onopensettings?.()}>端末設定</button
      >
      {#if settingsReason}<span class="settings-reason">{settingsReason}</span
        >{/if}
    </div>
    {#if sessionPort && session}
      <div class="toolbar session" data-alarm-session>
        {#if scadaAck && ackGeneration !== undefined}
          <span role="status"
            >警報の確認者をログアウトすると、運転中の利用者名で ACK できます。</span
          >
        {:else}
          <span role="status"
            >{session.viewer
              ? "登録端末の閲覧者（個人 ID なし）"
              : snapshot?.server?.scadaAck && session.canAck
                ? "SCADA の確認者 " + session.username
                : alarmSessionText(session)}</span
          >
        {/if}
        <button
          type="button"
          disabled={sessionView.logoutBusy}
          onclick={() => sessionView.logout()}>ログアウト</button
        >
      </div>
    {:else if scadaAck && allowScadaAck && ackGeneration === undefined}
      <div class="toolbar session" data-ack-terminal>
        <span>ACK は端末名で記録します（個人 ID なし）</span>
        {#if !snapshot?.server?.embedded}
          <button
            type="button"
            onclick={openLogin}
            disabled={acking || !shownConnection}>個人でログイン</button
          >
        {/if}
      </div>
    {/if}
    {#if soundNotice}<p class="notice" role="status" data-alarm-sound-fallback>
        {soundNotice}
      </p>{/if}
    {#if buzzerIssue}<p class="notice" role="alert">{buzzerIssue}</p>{/if}
    {#if missed}
      <div class="notice missed" role="status" data-alarm-missed>
        <span>{alarmMissedText(missed)}</span>
        <button
          type="button"
          disabled={historyBusy}
          title={historyBusy
            ? "履歴の照会が終わってから押してください"
            : undefined}
          onclick={showMissedHistory}>警報履歴を開く</button
        >
        <button type="button" onclick={() => ondismissmissed?.()}>閉じる</button
        >
      </div>
    {/if}
    {#if gate}<ProvisionalGateNotice {gate} />{/if}
    <div
      role="tablist"
      aria-label="アラーム一覧の表示"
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
        onclick={() => showTab("current")}>現在</button
      >
      <button
        type="button"
        role="tab"
        id="alarm-list-tab-history"
        aria-controls="alarm-list-panel-history"
        aria-selected={tab === "history"}
        tabindex={tab === "history" ? 0 : -1}
        onclick={() => showTab("history")}>履歴</button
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
          {SHARED_PROVISIONAL_TEXT}
        </p>
      {:else}
        {#each current.notices as notice (notice)}
          <p class="notice" role="status" data-alarm-list-notice>{notice}</p>
        {/each}
        <div class="toolbar">
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">表示</span><select
              class="banto-field-control"
              aria-label="アラーム一覧の絞り込み"
              bind:value={filter}
              ><option value="all">すべて</option><option value="unavailable"
                >評価不能だけ</option
              ></select
            ></label
          >
          {#if ackStep !== "denied"}
            <button
              type="button"
              disabled={!canAck || !selectedTargets.length}
              onclick={() => ack(false)}>選んだ警報を ACK</button
            >
            <button
              type="button"
              disabled={!canAck || !allTargets.length}
              onclick={() => ack(true)}>すべて ACK</button
            >
          {:else}
            <span data-alarm-ack-denied
              >この利用者には ACK の権限がありません</span
            >
          {/if}
        </div>
        {#if ackIssue}<p class="notice" role="alert">{ackIssue}</p>{/if}
        {#if results.size}
          <ul class="results" aria-label="ACK の結果" data-alarm-ack-results>
            {#each [...results] as [id, result] (id)}
              <li data-ack-result={result.kind}>
                {result.name}: {result.text}
              </li>
            {/each}
          </ul>
        {/if}
        <div class="table-wrap">
          <table aria-label="現在の警報">
            <thead>
              <tr>
                <th scope="col"><span class="sr-only">選択</span></th>
                <th scope="col">状態</th>
                <th scope="col">重要度</th>
                <th scope="col">発生</th>
                <th scope="col">名前</th>
                <th scope="col">限界</th>
                <th scope="col">メッセージ</th>
                <th scope="col">評価不能</th>
                <th scope="col">ACK の結果</th>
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
                      aria-label={`${row.name} を選ぶ`}
                      disabled={!row.unacked || !canAck}
                      checked={alarmRowSelected(row, selected)}
                      onchange={(event) =>
                        toggle(row, event.currentTarget.checked)}
                    /></td
                  >
                  <td class="state">{row.stateText}</td>
                  <td>{row.severityText}</td>
                  <td>{row.time}</td>
                  <td class="text" lang={row.nameLang ?? originalLocale}
                    >{row.name}</td
                  >
                  <td>{row.limitLabel ?? ""}</td>
                  <td class="text" lang={row.messageLang ?? originalLocale}
                    >{row.message}</td
                  >
                  <td
                    >{row.unavailableText}{#if row.changedWhileUnavailable}<span
                        class="changed-mark"
                        title={CHANGED_WHILE_UNAVAILABLE.title}
                        data-changed-while-unavailable
                        >{CHANGED_WHILE_UNAVAILABLE.mark}</span
                      >{/if}</td
                  >
                  <td data-alarm-row-result
                    >{results.get(row.conditionId)?.text ?? ""}</td
                  >
                </tr>
              {:else}
                {#if !current.engineRow && !current.notices.length}
                  <tr><td colspan="9">出ている警報はありません。</td></tr>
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
          警報の Engine
          がありません（ブラウザ版）。警報の履歴はデスクトップ版で照会できます。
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
            ><span class="banto-field-label">開始（ローカル時刻）</span><input
              class="banto-field-control"
              type="datetime-local"
              step="1"
              bind:value={historyFrom}
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">終了（ローカル時刻）</span><input
              class="banto-field-control"
              type="datetime-local"
              step="1"
              bind:value={historyTo}
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">種類</span><select
              class="banto-field-control"
              bind:value={historyKind}
              ><option value="">すべて</option
              >{#each ALARM_EVENT_KINDS as [value, text] (value)}<option {value}
                  >{text}</option
                >{/each}</select
            ></label
          >
          <button type="submit" disabled={historyBusy}>照会</button>
        </form>
        {#if locale && locale !== originalLocale}
          <p class="notice" role="status" data-history-original>
            履歴の警報名は原文で表示します。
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
            {historyIssue}
          </p>{/if}
        <div class="table-wrap">
          <table aria-label="警報の履歴">
            <thead>
              <tr>
                <th scope="col">時刻</th>
                <th scope="col">種類</th>
                <th scope="col">警報の id</th>
                <th scope="col">名前</th>
                <th scope="col">限界</th>
                <th scope="col">判定の限界</th>
                <th scope="col">値</th>
                <th scope="col">source timestamp</th>
                <th scope="col">メッセージ</th>
                <th scope="col">備考</th>
              </tr>
            </thead>
            <tbody>
              {#each historyRows as row (row.seq)}
                <tr data-alarm-event={row.seq}>
                  <td>{row.time}</td>
                  <td>{row.kindText}</td>
                  <td>{row.alarmId}</td>
                  <td>{row.name}</td>
                  <td>{row.limitLabel}</td>
                  <td>{row.limit}</td>
                  <td>{row.value}</td>
                  <td>{row.sourceTime}</td>
                  <td>{row.message}</td>
                  <td>{row.note}</td>
                </tr>
              {:else}
                {#if historyLoaded}
                  <tr
                    ><td colspan="10">該当する警報イベントはありません。</td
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
            onclick={() => loadHistory(true)}>続きを読む</button
          >
        {/if}
      {/if}
    </div>
  </div>
</Modal>

<AlarmServerLogin
  open={loginOpen}
  port={sessionPort}
  connectionId={loginConnection}
  need={snapshot?.server?.scadaAck ? "scada" : "ack"}
  user={session?.viewer ? "" : (session?.username ?? "")}
  onlogin={() => sessionView.read()}
  onclose={closeLogin}
>
  {#if snapshot?.server?.scadaAck}
    Hub にログインすると、ACK に利用者名と登録端末名を記録します。
  {:else}
    ACK は警報サーバーにログインした人の名前で記録します。ログインの後、もう一度
    ACK を押してください。
  {/if}
</AlarmServerLogin>

<style>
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
