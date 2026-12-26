<script lang="ts">
  // 画面に置く「今出ている警報」の一覧。仕様: docs/design/graphics/event-list-part.md
  import AlarmCurrentTable from "./AlarmCurrentTable.svelte";
  import {
    alarmAckRefusalText,
    alarmAckResultText,
    type AlarmListCurrent,
  } from "../alarm-list";
  import { createAlarmAck } from "./alarm-ack.svelte";
  import {
    alarmAckScope,
    getAlarmAckHost,
    NO_ALARM_SESSION,
  } from "./alarm-ack-host";
  import { alarmServerAckRefusalText } from "../alarm-server-session";
  import { inAlarmTable } from "../alarm-tables";
  import {
    alarmCurrentListOf,
    alarmLabelViewOf,
    alarmOriginalLang,
    alarmTableName,
    alarmViewApplied,
    alarmViewProjectId,
    alarmViewBlink,
  } from "../alarm-view-state.svelte";
  import { outsideUnacked } from "../event-list";
  import { sampleAlarmList } from "../event-list-sample";
  import type { DisplayLocale } from "../localization.svelte";
  import { getDisplayLocale } from "../operator/shape-language";
  import * as m from "../paraglide/messages.js";
  import type { AlarmCurrentShape, NavTarget } from "../project";
  import EventListFrame from "./EventListFrame.svelte";
  let {
    shape,
    width,
    height,
    sample = false,
    onnavigate,
  }: {
    shape: AlarmCurrentShape;
    width: number;
    height: number;
    /** 編集画面。実際の警報を読まず、見本の行を出す。 */
    sample?: boolean;
    /** 「一覧を開く」を押したとき。無いときはボタンを出さない（編集中・埋め込みなど）。 */
    onnavigate?: (target: NavTarget) => void;
  } = $props();

  // 運転表示の中ではその言語。編集の画面は日本語で、名前とメッセージは原文。
  const displayLocale = getDisplayLocale();
  const locale = $derived(displayLocale?.() ?? null);
  const ui = $derived<DisplayLocale>(locale ?? "ja");
  const all: AlarmListCurrent = $derived(
    sample ? sampleAlarmList() : alarmCurrentListOf(locale),
  );
  // 出す表（docs/design/runtime/alarm-labels.md の L5）。
  const tables = $derived(
    shape.table && !sample ? alarmLabelViewOf(locale).tables : [],
  );
  const table = $derived(tables.find(({ id }) => id === shape.table));
  /**
   * 種別が分からず表に分けられない。黙って隠さず、すべての警報を出す。警報が 0 件でも
   * 知らせる（指定した表が 0 件なのか、分けていないのかを見分けるため）。
   */
  const unsplit = $derived(
    !!shape.table && !sample && !table && alarmViewApplied(),
  );
  const current: AlarmListCurrent = $derived({
    ...all,
    notices: unsplit
      ? [...all.notices, m.event_list_unsplit({}, { locale: ui })]
      : all.notices,
    rows: table
      ? all.rows.filter((row) => inAlarmTable(row.labels, table, tables))
      : all.rows,
  });
  const title = $derived(
    table
      ? { text: table.name, lang: table.lang }
      : {
          text:
            (sample && shape.table && alarmTableName(shape.table)) ||
            m.event_list_alarm_current({}, { locale: ui }),
          lang: ui,
        },
  );
  /**
   * 件数を言えるか。監視できていないときや、理由だけがあって行の無いとき（停止中など）は、
   * 0 件と読ませない。履歴に書けないなどの注意だけなら、行のとおりに数える。
   */
  const counted = $derived(
    !all.engineRow && (!all.notices.length || all.rows.length > 0),
  );
  const alarms = $derived(current.rows.filter((row) => row.state !== "normal"));
  const unacked = $derived(alarms.filter((row) => row.unacked).length);
  /** この表に出していない未確認の数。 */
  const elsewhere = $derived(
    all.rows.filter((row) => row.unacked).length -
      current.rows.filter((row) => row.unacked).length,
  );
  const unevaluated = $derived(
    current.rows.filter((row) => row.unavailable !== null).length,
  );

  // 窓を開ける所（編集中・埋め込み・小窓・ブラウザの運転端末のほか）でだけ ACK できる。
  const host = getAlarmAckHost();
  const ackable = $derived(
    !!shape.ack && !sample && !!onnavigate && !!host?.feed()?.ack,
  );
  const ack = createAlarmAck({
    // 窓やメニューを開いている間は `onnavigate` が外れるが、選択と結果は残す。
    open: () => !!shape.ack && !sample,
    feed: () => host?.feed(),
    snapshot: () => host?.snapshot() ?? null,
    ready: () => ackable && host?.snapshotCurrent() === true,
    current: () => current,
    currentLang: alarmOriginalLang,
    sessionView: NO_ALARM_SESSION,
    allowScadaAck: () => host?.allowScadaAck() === true,
    ackGeneration: () => host?.ackGeneration(),
    onrefresh: () => host?.onrefresh(),
    scope: () => (host ? alarmAckScope(host, alarmViewProjectId()) : null),
  });
  /** 表に選択の欄を出す。見本では押せない形だけを出す。 */
  const selection = $derived(
    sample
      ? shape.ack
        ? {
            selected: new Map(),
            results: new Map(),
            canAck: false,
            toggle: () => {},
          }
        : undefined
      : ackable && ack.step === "send"
        ? ack
        : undefined,
  );
  /** 別の人のログインが警報サーバーにあるときは、窓で確かめて送る。 */
  const issueText = $derived(
    !ack.issue
      ? ""
      : ack.issue.reason === "alarm_session_changed"
        ? m.event_list_ack_in_list({}, { locale: ui })
        : ack.issue.server
          ? alarmServerAckRefusalText(ack.issue.reason, ui)
          : alarmAckRefusalText(ack.issue.reason, ui),
  );
  function sendAck(event: MouseEvent) {
    event.stopPropagation();
    // 選択の欄を出していない所と、表を出せない枠では送らない。
    if (selection !== ack || root?.hasAttribute("data-cramped")) return;
    void ack.send(false);
  }

  /**
   * 理由と件数も入らない枠で、代わりに出す一言（重いものを先に）。ほかの表の未確認は、
   * この表の未確認・評価不能と並べて残す。
   */
  const brief = $derived.by(() => {
    if (sample) return "枠が小さすぎます";
    if (!counted) return m.event_list_brief_unmonitored({}, { locale: ui });
    const others = elsewhere
      ? [m.event_list_brief_elsewhere({}, { locale: ui })]
      : [];
    if (unacked)
      return [m.event_list_brief_unacked({}, { locale: ui }), ...others];
    if (unevaluated)
      return [...others, m.event_list_brief_unevaluated({}, { locale: ui })];
    if (elsewhere) return others;
    if (current.notices.length)
      return m.event_list_brief_notice({}, { locale: ui });
    if (alarms.length) return m.event_list_brief_active({}, { locale: ui });
    return m.event_list_brief_none({}, { locale: ui });
  });

  let root = $state<HTMLDivElement>();
  let scroller = $state<HTMLDivElement>();
  let outside = $state(0);

  /** 枠の外にある未確認の数。スクロールのたびに数え直す。 */
  function countOutside() {
    const table = scroller?.querySelector("table");
    if (!root || !scroller || !table) return;
    if (root.hasAttribute("data-cramped")) {
      outside = unacked;
      return;
    }
    outside = outsideUnacked(
      [...table.querySelectorAll<HTMLElement>("[data-alarm-row]")].map(
        (row) => ({
          top: row.offsetTop,
          height: row.offsetHeight,
          unacked: row.classList.contains("unacked"),
        }),
      ),
      scroller.scrollTop + (table.tHead?.offsetHeight ?? 0),
      scroller.scrollTop +
        scroller.clientHeight -
        // 下端に重ねた ACK の結果に隠れる分。
        (root.hasAttribute("data-float-results")
          ? (root.querySelector<HTMLElement>(".results")?.offsetHeight ?? 0)
          : 0),
    );
  }
</script>

{#snippet counts()}
  {#if counted}<span data-event-list-count
      >{m.banner_count({ count: alarms.length, unacked }, { locale: ui })}</span
    >{/if}
  {#if current.engineRow && (unevaluated || outside || elsewhere)}<span
      data-event-list-last>{m.event_list_last({}, { locale: ui })}</span
    >{/if}
  {#if unevaluated}<span class="outside" data-event-list-unevaluated
      >{m.event_list_unevaluated({ count: unevaluated }, { locale: ui })}</span
    >{/if}
  {#if outside && !sample}<span class="outside" data-event-list-outside
      >{m.event_list_outside({ count: outside }, { locale: ui })}</span
    >{/if}
  {#if elsewhere}<span class="outside" data-event-list-elsewhere
      >{m.event_list_elsewhere({ count: elsewhere }, { locale: ui })}</span
    >{/if}
{/snippet}
{#snippet actions()}
  {#if selection}<button
      type="button"
      class="ack"
      disabled={!selection.canAck || !ack.selectedTargets.length}
      data-event-list-ack
      onclick={sendAck}
      >{ack.selectedTargets.length
        ? m.event_list_ack(
            { count: ack.selectedTargets.length },
            { locale: ui },
          )
        : m.alarm_list_ack_selected({}, { locale: ui })}</button
    >{:else if ackable}<span data-event-list-ack-reason
      >{ack.step === "denied"
        ? m.alarm_list_ack_denied({}, { locale: ui })
        : m.event_list_ack_in_list({}, { locale: ui })}</span
    >{/if}
{/snippet}
{#snippet results()}
  <div class="results" data-event-list-results>
    {#if issueText}<span role="alert">{issueText}</span>{/if}
    {#if ack.results.size}
      <ul aria-label={m.alarm_list_ack_results({}, { locale: ui })}>
        {#each [...ack.results] as [id, { name, nameLang, result }] (id)}
          <li data-ack-result={result.kind}>
            <span lang={nameLang || undefined}>{name}</span>: {alarmAckResultText(
              result,
              ui,
            )}
          </li>
        {/each}
      </ul>
    {/if}
    <button
      type="button"
      onclick={(event) => {
        event.stopPropagation();
        ack.dismiss();
      }}>{m.bar_close({}, { locale: ui })}</button
    >
  </div>
{/snippet}
<EventListFrame
  {shape}
  {width}
  {height}
  {sample}
  {ui}
  title={title.text}
  titleLang={title.lang}
  {brief}
  engineRow={current.engineRow}
  notices={current.notices}
  changed={current}
  tab={table?.view === "current" ? table.id : "current"}
  {counts}
  actions={selection || ackable ? actions : undefined}
  results={ackable && (issueText || ack.results.size) ? results : undefined}
  bind:root
  {scroller}
  onfit={countOutside}
  {onnavigate}
>
  <AlarmCurrentTable
    {current}
    ack={selection}
    columns={shape.columns}
    currentLang={alarmOriginalLang()}
    locale={ui}
    part
    blink={!sample && alarmViewBlink()}
    bind:scroller
    onscroll={countOutside}
  />
</EventListFrame>
