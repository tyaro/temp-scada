<script lang="ts">
  import { takeAlarmListTab } from "../alarm-view-state.svelte";
  import { tick, untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import AlarmServerLogin from "./AlarmServerLogin.svelte";
  import ProvisionalGateNotice from "../ProvisionalGateNotice.svelte";
  import type { ProvisionalGateState } from "../provisional-gate-state.svelte";
  import { GATE_TEXTS } from "../provisional-gate";
  import { silenceNoteText, type SilenceNote } from "./silence";
  import * as m from "../paraglide/messages.js";
  import { createAlarmAck } from "./alarm-ack.svelte";
  import AlarmCurrentTable from "./AlarmCurrentTable.svelte";
  import AlarmHistoryTable from "./AlarmHistoryTable.svelte";
  import AlarmLabelFilter from "./AlarmLabelFilter.svelte";
  import {
    ALARM_ROW_KINDS,
    alarmLabelView,
    inAlarmTable,
    matchesLabelChoice,
    type AlarmLabelChoice,
  } from "../alarm-tables";
  import { ALARM_CLASS_LABEL } from "../alarm-labels";
  import type { AlarmSettings } from "../alarms";
  import {
    alarmEventIdentity,
    type AlarmHistoryRead,
  } from "./alarm-history-source.svelte";
  import type { AlarmHistoryTail } from "./alarm-history-tail";
  import {
    createAlarmHistoryWindow,
    withOlder,
  } from "./alarm-history-window.svelte";
  import { createEventHold } from "../event-hold.svelte";
  import { trackAlarmSession } from "./alarm-session-view.svelte";
  import type { AlarmSnapshot } from "../alarm-mirror";
  import type { DisplayLocale } from "../localization.svelte";
  import {
    ALARM_EVENT_KINDS,
    ALARM_HISTORY_PAGE,
    alarmAckRefusalText,
    alarmAckResultText,
    alarmBuzzerText,
    alarmHistoryReplacedText,
    alarmHistoryRow,
    alarmListCurrent,
    alarmMissedText,
    alarmEventKindText,
    alarmHistoryIssueText,
    type AlarmListFilter,
  } from "../alarm-list";
  import {
    alarmSettingsEntryReason,
    alarmSoundFallbackNotice,
  } from "../alarm-settings";
  import type { AlarmFeed } from "../project-file-service";
  import {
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
    historyTail = null,
    synced = true,
    missed = null,
    ondismissmissed,
    projectId,
    projectRevision,
    alarms,
    onclose,
    onrefresh,
    focusFallback,
    onopensettings,
    onstopbuzzer,
    gate,
    sharedProvisional = false,
    snapshotCurrent,
    viewer,
    allowScadaAck = false,
    ackGeneration,
    locale = null,
    originalLocale = "ja",
  }: {
    open: boolean;
    snapshot: AlarmSnapshot | null;
    feed?: AlarmFeed;
    readError?: string | null;
    /** `snapshot` が今の `feed` から取ったもの。違う間は ACK を送らない。 */
    snapshotCurrent: boolean;
    /** 見ている利用者とログインの印。替わったら、履歴の行・選択・ACK の結果を捨てる。 */
    viewer: string;
    /** 配信で届いた履歴の続きと、配信が追いついているか（#480 L1）。 */
    historyTail?: AlarmHistoryTail | null;
    synced?: boolean;
    /** この端末の取りこぼしの間（#480 P6b-2c）。消すか履歴を開くまで出す。 */
    missed?: { readonly fromMs: number; readonly toMs: number } | null;
    ondismissmissed?: () => void;
    projectId: string;
    projectRevision: number;
    /** Project の種別・表・区分（#480 L4b）。 */
    alarms?: AlarmSettings;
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
  /** 固定の文の言語。 */
  const ui = $derived<DisplayLocale>(locale ?? "ja");
  const settingsReason = $derived(alarmSettingsEntryReason(feed, ui));
  const soundNotice = $derived(
    alarmSoundFallbackNotice(snapshot?.buzzerSound, ui),
  );

  // 表のタブと、種別・区分の列（#480 L4b、docs/design/runtime/alarm-labels.md §6.1）。
  const labelView = $derived(alarmLabelView(snapshot, projectId, alarms));
  const tables = $derived(labelView.tables);
  const labelFields = $derived(
    labelView.fields.filter((field) => !field.retired),
  );
  const areaFields = $derived(
    labelView.fields.filter((field) => field.key !== ALARM_CLASS_LABEL),
  );
  /** 選んだタブ。`current`・`history` か、表の id。 */
  let chosenTab = $state("current");
  /** 選んだ表が出せなくなったら「現在」にし、また出せるようになれば戻る。 */
  const table = $derived(tables.find((item) => item.id === chosenTab) ?? null);
  const tab = $derived(
    table || chosenTab === "history" ? chosenTab : "current",
  );
  const panel = $derived<"current" | "history">(
    tab === "history" || table?.view === "events" ? "history" : "current",
  );
  const tabs = $derived([
    {
      id: "current",
      panel: "current",
      name: tables.length
        ? m.alarm_list_current_all({}, { locale: ui })
        : m.alarm_list_current({}, { locale: ui }),
      lang: ui,
    },
    ...tables.map((item) => ({
      id: item.id,
      panel: item.view === "events" ? "history" : "current",
      name: item.name,
      lang: originalLocale,
    })),
    {
      id: "history",
      panel: "history",
      name: tables.length
        ? m.alarm_list_history_all({}, { locale: ui })
        : m.alarm_list_history({}, { locale: ui }),
      lang: ui,
    },
  ]);
  /** 最後に見せた履歴のタブ。今の表を見ている間も、履歴の行を捨てない。 */
  let historyTab = $state("history");
  // 選んでいる表の見せ方が変わって、履歴の側に移ったときも合わせる。
  $effect.pre(() => {
    if (panel === "history") historyTab = tab;
  });
  const historyTable = $derived(
    tables.find((item) => item.id === historyTab && item.view === "events") ??
      null,
  );
  /** 載せる種別の無い、起きた順の表。照会すると全部引いてしまう。 */
  const emptyTable = $derived(
    !!historyTable && !historyTable.rest && !historyTable.classes.length,
  );
  let filter = $state<AlarmListFilter>("all");
  /** 今出ている警報の、種別と区分の絞り込み。 */
  let labelChoice = $state.raw<AlarmLabelChoice>({});
  /** 効いている絞り込み。種別は表が決めるので、表では使わない。 */
  const currentChoice = $derived(
    Object.fromEntries(
      Object.entries(labelChoice).filter(
        ([key]) =>
          (key !== ALARM_CLASS_LABEL || !table) &&
          labelFields.some((field) => field.key === key),
      ),
    ),
  );
  // 絞り込みは、開くたびに解く。
  $effect(() => {
    if (!open) clearFilters();
  });
  function clearFilters() {
    filter = "all";
    labelChoice = {};
  }
  // 警報サーバーへのログイン（#480 P6b-3、§6）。server の写しの feed にだけある。
  const sessionPort = $derived(feed?.alarmSession);
  // 見せている間は host に数えてもらい、遅れた応答を捨てる（共通の部品）。
  const sessionView = trackAlarmSession(
    () => sessionPort,
    () => open,
  );
  const session = $derived(sessionView.session);
  const scadaAck = $derived(snapshot?.server?.scadaAck === true);
  let buzzerIssue = $state<SilenceNote | null>(null);

  const history = createAlarmHistoryWindow({
    open: () => open,
    shown: () => panel === "history" && !emptyTable,
    table: () => historyTable,
    labelKeys: () => labelView.fields.map((field) => field.key),
    feed: () => feed,
    snapshot: () => snapshot,
    viewer: () => viewer,
    tail: () => historyTail,
    synced: () => synced,
    originalLangOf,
  });
  let historyScroller = $state<HTMLDivElement>();
  let tabList = $state<HTMLDivElement>();
  // 先頭より下を見ている間は、届いた出来事で表を動かさない（画面の部品と同じ）。
  const hold = createEventHold<AlarmHistoryRead>({
    owner: () => history.listing,
    latest: () => history.rows,
    identity: alarmEventIdentity,
    renew: (held) => withOlder(held, history.rows),
    page: ALARM_HISTORY_PAGE,
    scroller: () => historyScroller,
    locale: () => ui,
  });
  // 照会し直した表は先頭から見せる。
  $effect(() => {
    history.listing;
    if (historyScroller) historyScroller.scrollTop = 0;
  });
  const historyRows = $derived(
    (hold.rows ?? []).map(({ read, context, lang }) => ({
      ...alarmHistoryRow(read, context, ui),
      lang,
    })),
  );
  const historyReplacedText = $derived(
    alarmHistoryReplacedText(history.replaced, ui),
  );
  // 画面の部品の「一覧を開く」は、その部品と同じ表を開く。
  $effect(() => {
    if (!open) return;
    const next = takeAlarmListTab();
    if (next) untrack(() => showTab(next));
  });
  const listed = $derived(
    alarmListCurrent(snapshot, {
      feed: !!feed,
      readError,
      projectId,
      projectRevision,
      locale,
    }),
  );
  const currentTable = $derived(table?.view === "current" ? table : null);
  const current = $derived({
    ...listed,
    rows: listed.rows.filter(
      (row) =>
        (filter === "all" || row.unavailable !== null) &&
        (!currentTable || inAlarmTable(row.labels, currentTable, tables)) &&
        matchesLabelChoice(row.labels, currentChoice),
    ),
  });
  const unackedIds = $derived(
    new Set(
      listed.rows.filter((row) => row.unacked).map((row) => row.conditionId),
    ),
  );
  /** 履歴のタブが、一部の警報だけを見せ得る（表があるか、種別・区分で絞っている）。 */
  const historyPartial = $derived(tables.length > 0 || history.labelled);
  /** この画面に出ていない未確認の数。 */
  const hiddenUnacked = $derived(
    sharedProvisional
      ? 0
      : panel === "current"
        ? unackedIds.size - current.rows.filter((row) => row.unacked).length
        : historyPartial
          ? unackedIds.size
          : 0,
  );
  let currentPanel = $state<HTMLDivElement>();
  /** 「現在（すべて）」を絞り込みなしで開き、その警報（無ければ表）へ移る。 */
  async function showAll(alarmId?: string) {
    clearFilters();
    showTab("current");
    await tick();
    const row = alarmId
      ? currentPanel?.querySelector<HTMLElement>(
          `[data-alarm-row="${CSS.escape(alarmId)}"]`,
        )
      : null;
    row?.scrollIntoView({ block: "nearest" });
    (
      row?.querySelector<HTMLElement>("input:not(:disabled)") ??
      tabList?.querySelector<HTMLElement>('[aria-selected="true"]')
    )?.focus({ preventScroll: true });
  }
  // 選択・送信・結果・ログインの小窓（画面の部品と共用）。
  const ack = createAlarmAck({
    open: () => open,
    feed: () => feed,
    snapshot: () => snapshot,
    ready: () => snapshotCurrent,
    current: () => current,
    currentLang: () => currentLang,
    sessionView,
    allowScadaAck: () => allowScadaAck,
    ackGeneration: () => ackGeneration,
    onrefresh: () => onrefresh(),
    scope: () => viewer,
  });

  /** 消音と任意の ACK に、画面が表示中の確認者を使う。 */
  async function silenceBuzzer() {
    if (!feed?.silenceBuzzer) return;
    buzzerIssue = null;
    buzzerIssue = await onstopbuzzer(session);
  }

  function showTab(next: string) {
    chosenTab = next;
    if (panel === "history") {
      historyTab = next;
      // 起きた順の表は、警報の出来事だけを出す。
      if (historyTable && !ALARM_ROW_KINDS.includes(history.filters.kind))
        history.filters.kind = "";
    }
    // 履歴を開いたら取りこぼしの案内は役目を終える（オーナーの依頼）。
    if (next === "history" && missed) ondismissmissed?.();
  }

  /**
   * 取りこぼした間の履歴を開く。間はこの端末の時計で、履歴の時刻は警報サーバーの時計
   * なので、時計のずれで漏らさないよう期間で絞らず新しい順に照会する（#547 オーナー）。
   */
  function showMissedHistory() {
    // 照会の最中は押せない（条件だけ変えて案内を消し、照会されないのを防ぐ。#547 Codex）。
    if (!missed || history.busy) return;
    Object.assign(history.filters, {
      from: "",
      to: "",
      kind: "",
      labels: {},
    });
    showTab("history");
    void history.load(false);
  }
  function tabKey(event: KeyboardEvent) {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const step = event.key === "ArrowLeft" ? -1 : 1;
    const at = tabs.findIndex((item) => item.id === tab) + step;
    showTab(
      event.key === "Home"
        ? "current"
        : event.key === "End"
          ? "history"
          : tabs[(at + tabs.length) % tabs.length].id,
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
              onclick={ack.openLogin}
              disabled={ack.acking || !ack.shownConnection}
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
            disabled={history.busy}
            title={history.busy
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
        bind:this={tabList}
        aria-label={m.alarm_list_tabs({}, { locale: ui })}
        tabindex="-1"
        onkeydown={tabKey}
      >
        {#each tabs as item (item.id)}
          <button
            type="button"
            role="tab"
            id={`alarm-list-tab-${item.id}`}
            aria-controls={`alarm-list-panel-${item.panel}`}
            aria-selected={tab === item.id}
            tabindex={tab === item.id ? 0 : -1}
            lang={item.lang}
            onclick={() => showTab(item.id)}>{item.name}</button
          >
        {/each}
      </div>
      {#if hiddenUnacked}
        <button
          type="button"
          class="hidden-unacked"
          data-alarm-hidden-unacked={hiddenUnacked}
          onclick={() => showAll()}
          >{m.alarm_list_hidden_unacked(
            { count: hiddenUnacked },
            { locale: ui },
          )}</button
        >
      {/if}

      <div
        role="tabpanel"
        id="alarm-list-panel-current"
        aria-labelledby={`alarm-list-tab-${panel === "current" ? tab : "current"}`}
        bind:this={currentPanel}
        hidden={panel !== "current"}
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
            <AlarmLabelFilter
              fields={table ? areaFields : labelView.fields}
              choice={labelChoice}
              onchange={(next) => (labelChoice = next)}
              locale={ui}
              originalLang={currentLang}
            />
            {#if ack.step !== "denied"}
              <button
                type="button"
                disabled={!ack.canAck || !ack.selectedTargets.length}
                onclick={() => ack.send(false)}
                >{m.alarm_list_ack_selected({}, { locale: ui })}</button
              >
              <button
                type="button"
                disabled={!ack.canAck || !ack.allTargets.length}
                onclick={() => ack.send(true)}
                >{m.alarm_list_ack_shown(
                  { count: ack.allTargets.length },
                  { locale: ui },
                )}</button
              >
            {:else}
              <span data-alarm-ack-denied
                >{m.alarm_list_ack_denied({}, { locale: ui })}</span
              >
            {/if}
          </div>
          {#if ack.issue}<p class="notice" role="alert">
              {ack.issue.server
                ? alarmServerAckRefusalText(ack.issue.reason, ui)
                : alarmAckRefusalText(ack.issue.reason, ui)}
            </p>{/if}
          {#if ack.results.size}
            <ul
              class="results"
              aria-label={m.alarm_list_ack_results({}, { locale: ui })}
              data-alarm-ack-results
            >
              {#each [...ack.results] as [id, { name, nameLang, result }] (id)}
                <li data-ack-result={result.kind}>
                  <span lang={nameLang}>{name}</span>: {alarmAckResultText(
                    result,
                    ui,
                  )}
                </li>
              {/each}
            </ul>
          {/if}
          <AlarmCurrentTable
            {current}
            {ack}
            {labelFields}
            {currentLang}
            locale={ui}
          />
        {/if}
      </div>

      <div
        role="tabpanel"
        id="alarm-list-panel-history"
        aria-labelledby={`alarm-list-tab-${historyTable?.id ?? "history"}`}
        hidden={panel !== "history"}
      >
        {#if !feed?.history}
          <p class="notice" role="status">
            {m.alarm_history_no_feed({}, { locale: ui })}
          </p>
        {:else if emptyTable}
          <p class="notice" role="status" data-alarm-table-empty>
            {m.alarm_table_empty({}, { locale: ui })}
          </p>
        {:else}
          <form
            class="toolbar"
            onsubmit={(event) => {
              event.preventDefault();
              void history.load(false);
            }}
          >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_from({}, { locale: ui })}</span
              ><input
                class="banto-field-control"
                type="datetime-local"
                step="1"
                bind:value={history.filters.from}
              /></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_to({}, { locale: ui })}</span
              ><input
                class="banto-field-control"
                type="datetime-local"
                step="1"
                bind:value={history.filters.to}
              /></label
            >
            <label class="banto-field banto-field--stacked"
              ><span class="banto-field-label"
                >{m.alarm_history_kind({}, { locale: ui })}</span
              ><select
                class="banto-field-control"
                bind:value={history.filters.kind}
                ><option value="">{m.alarm_list_all({}, { locale: ui })}</option
                >{#each ALARM_EVENT_KINDS.filter(([kind]) => !historyTable || ALARM_ROW_KINDS.includes(kind)) as [value] (value)}<option
                    {value}>{alarmEventKindText(value, ui)}</option
                  >{/each}</select
              ></label
            >
            <AlarmLabelFilter
              history
              fields={historyTable ? areaFields : labelView.fields}
              choice={history.filters.labels}
              onchange={(next) => (history.filters.labels = next)}
              locale={ui}
              originalLang={currentLang}
            />
            <button type="submit" disabled={history.busy}
              >{m.alarm_history_search({}, { locale: ui })}</button
            >
          </form>
          {#if labelView.fields.length}
            <p class="note">{m.alarm_table_history_note({}, { locale: ui })}</p>
          {/if}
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
          {#if history.issue}<p class="notice" role="alert">
              {alarmHistoryIssueText(history.issue, ui)}
            </p>{/if}
          {#if history.progress}<p
              class="notice"
              role="status"
              data-history-progress={history.progress}
            >
              {history.progress === "filling"
                ? m.alarm_history_filling({}, { locale: ui })
                : m.alarm_history_stopped({}, { locale: ui })}
            </p>{/if}
          {#if hold.freshText}<button
              type="button"
              class="fresh"
              data-history-new
              onclick={hold.showLatest}>{hold.freshText}</button
            >{/if}
          <AlarmHistoryTable
            bind:scroller={historyScroller}
            onscroll={hold.scrolled}
            rows={historyRows}
            {labelFields}
            labelLang={currentLang}
            unacked={historyPartial ? unackedIds : undefined}
            currentTab={tabs[0].name}
            onopencurrent={showAll}
            empty={history.loaded
              ? m.alarm_history_empty({}, { locale: ui })
              : ""}
            locale={ui}
          />
          {#if history.more}
            <button
              type="button"
              disabled={history.busy}
              onclick={() => history.load(true)}
              >{m.alarm_history_more({}, { locale: ui })}</button
            >
          {/if}
        {/if}
      </div>
    </div>
  </Modal>
</div>

<AlarmServerLogin
  open={ack.loginOpen}
  port={sessionPort}
  connectionId={ack.loginConnection}
  {viewer}
  need={snapshot?.server?.scadaAck ? "scada" : "ack"}
  user={session?.viewer ? "" : (session?.username ?? "")}
  onlogin={() => sessionView.read()}
  onclose={ack.closeLogin}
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
    flex-wrap: wrap;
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
  .fresh,
  .hidden-unacked {
    justify-self: start;
  }
  .hidden-unacked {
    font-weight: 700;
  }
  .note {
    margin: 0;
    font-size: 0.85em;
    color: var(--banto-text-muted, inherit);
  }
  .results {
    margin: 0;
    padding-left: 1.2rem;
  }
</style>
