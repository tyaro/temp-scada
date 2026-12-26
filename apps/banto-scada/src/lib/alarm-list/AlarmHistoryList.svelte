<script lang="ts">
  // 画面に置く「警報の履歴」の一覧。仕様: docs/design/graphics/event-list-part.md
  import { formatAlarmBannerTime } from "../alarm-banner";
  import {
    ALARM_HISTORY_PAGE,
    alarmHistoryIssueText,
    alarmHistoryQuery,
    alarmHistoryRow,
  } from "../alarm-list";
  import { alarmCurrentListOf } from "../alarm-view-state.svelte";
  import { sampleAlarmHistory } from "../event-list-sample";
  import { createEventHold } from "../event-hold.svelte";
  import { EventReadTimeout } from "../event-reader";
  import type { DisplayLocale } from "../localization.svelte";
  import { getDisplayLocale } from "../operator/shape-language";
  import * as m from "../paraglide/messages.js";
  import type { AlarmHistoryShape, NavTarget } from "../project";
  import { alarmReasonOf } from "./alarm-ack.svelte";
  import {
    alarmEventIdentity,
    getAlarmHistory,
    type AlarmHistoryRead,
  } from "./alarm-history-source.svelte";
  import { createAlarmPartTable } from "./alarm-part-table.svelte";
  import AlarmHistoryTable from "./AlarmHistoryTable.svelte";
  import EventListFrame from "./EventListFrame.svelte";
  let {
    shape,
    width,
    height,
    sample = false,
    onnavigate,
  }: {
    shape: AlarmHistoryShape;
    width: number;
    height: number;
    sample?: boolean;
    onnavigate?: (target: NavTarget) => void;
  } = $props();

  const displayLocale = getDisplayLocale();
  const ui = $derived<DisplayLocale>(displayLocale?.() ?? "ja");
  const locale = $derived(displayLocale?.() ?? null);
  /** 出す表。分けられないときは黙って隠さず、すべての警報の履歴を出す。 */
  const part = createAlarmPartTable({
    id: () => shape.table,
    sample: () => sample,
    locale: () => locale,
    ui: () => ui,
    title: () => m.alarm_history_table({}, { locale: ui }),
  });
  const table = $derived(part.table);
  /** 載せる種別の無い表。照会すると全部引いてしまう。 */
  const emptyTable = $derived(!!table && !table.rest && !table.classes.length);
  // 窓の「履歴」と同じ条件。表の種別で絞り、表では警報の出来事だけを引く。
  const asked = $derived(
    alarmHistoryQuery({ from: "", to: "", kind: "" }, null, undefined, table),
  );
  /** 照会の条件の文字列（中身が同じ間は同じ照会）。照会できなければ null。 */
  const query = $derived(
    "query" in asked && !emptyTable ? JSON.stringify(asked.query) : null,
  );
  const source = getAlarmHistory();
  const available = $derived(sample || source?.available === true);
  $effect(() => {
    if (!sample && query !== null) return source?.watch(query);
  });

  const answer = $derived(query === null ? undefined : source?.stateOf(query));
  /** 照会先か条件が替わるたびに別のものになる。 */
  const owner = $derived({ source: source?.owner, query });
  const latest = $derived(answer?.rows ?? null);
  let scroller = $state<HTMLDivElement>();
  const hold = createEventHold<AlarmHistoryRead>({
    owner: () => owner,
    latest: () => latest,
    identity: alarmEventIdentity,
    page: ALARM_HISTORY_PAGE,
    scroller: () => scroller,
    locale: () => ui,
  });

  const rows = $derived(
    sample
      ? sampleAlarmHistory()
      : (hold.rows ?? []).map(({ read, context, lang }) => ({
          ...alarmHistoryRow(read, context, ui),
          lang,
        })),
  );
  // 監視の理由は、今出ている警報の一覧・窓と同じ文。
  const monitoring = $derived(
    sample || !available ? null : alarmCurrentListOf(ui),
  );
  const reason = $derived(
    !answer?.error
      ? ""
      : answer.error instanceof EventReadTimeout
        ? m.event_list_no_answer({}, { locale: ui })
        : alarmHistoryIssueText({ failed: alarmReasonOf(answer.error) }, ui),
  );
  const notices = $derived(
    !available
      ? [m.event_list_history_unavailable({}, { locale: ui })]
      : [
          ...(emptyTable ? [m.alarm_table_empty({}, { locale: ui })] : []),
          ...("issue" in asked ? [alarmHistoryIssueText(asked.issue, ui)] : []),
          ...(answer?.stale
            ? [
                answer.okAtMs === null || !answer.rows
                  ? reason
                  : m.event_list_stale(
                      { time: formatAlarmBannerTime(answer.okAtMs) },
                      { locale: ui },
                    ) + (reason ? ` ${reason}` : ""),
              ]
            : []),
          ...(monitoring?.notices ?? []),
          ...(part.unsplitNotice || (part.unsplit && rows.length)
            ? [m.event_list_unsplit({}, { locale: ui })]
            : []),
        ],
  );
  const brief = $derived(
    sample
      ? "枠が小さすぎます"
      : !available || answer?.stale
        ? m.event_list_brief_stale({}, { locale: ui })
        : monitoring?.engineRow
          ? m.event_list_brief_unmonitored({}, { locale: ui })
          : notices.length
            ? m.event_list_brief_notice({}, { locale: ui })
            : m.event_list_brief_small({}, { locale: ui }),
  );
  const empty = $derived(
    !available || answer?.stale
      ? ""
      : latest
        ? m.alarm_history_empty({}, { locale: ui })
        : monitoring?.engineRow || notices.length
          ? ""
          : m.event_list_loading({}, { locale: ui }),
  );
</script>

{#snippet counts()}
  {#if rows.length && !sample}<span data-event-list-count
      >{m.event_list_latest({ count: rows.length }, { locale: ui })}</span
    >{/if}
  {#if hold.freshText}<button
      type="button"
      class="fresh"
      data-event-list-new
      onclick={hold.showLatest}>{hold.freshText}</button
    >{/if}
{/snippet}
<EventListFrame
  {shape}
  {width}
  {height}
  {sample}
  {ui}
  title={part.title.text}
  titleLang={part.title.lang}
  {brief}
  engineRow={monitoring?.engineRow ?? null}
  {notices}
  changed={[rows, hold.freshText]}
  tab={table?.view === "events" ? table.id : "history"}
  {counts}
  {scroller}
  {onnavigate}
>
  <AlarmHistoryTable
    {rows}
    {empty}
    columns={shape.columns}
    locale={ui}
    part
    bind:scroller
    onscroll={hold.scrolled}
  />
</EventListFrame>
