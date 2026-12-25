<script lang="ts">
  // 画面に置く「警報の履歴」の一覧。仕様: docs/design/graphics/event-list-part.md
  import { formatAlarmBannerTime } from "../alarm-banner";
  import {
    ALARM_HISTORY_PAGE,
    alarmHistoryIssueText,
    alarmHistoryRow,
  } from "../alarm-list";
  import { alarmCurrentListOf } from "../alarm-view-state.svelte";
  import { sampleAlarmHistory } from "../event-list-sample";
  import { EventReadTimeout, newEvents } from "../event-reader";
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
  const source = getAlarmHistory();
  const available = $derived(sample || source?.available === true);
  $effect(() => {
    if (!sample) return source?.watch();
  });

  const answer = $derived(source?.state);
  const latest = $derived(answer?.rows ?? null);
  /** 先頭より下を見ている間は、表を動かさず、見ていた行のままにする。 */
  let held = $state.raw<{
    owner: object;
    rows: readonly AlarmHistoryRead[];
  } | null>(null);
  /** 照会先か履歴そのものが替わった行は、持ち続けない。 */
  const current = (rows: typeof held) =>
    rows !== null &&
    latest !== null &&
    rows.owner === source?.owner &&
    // 空になったら、作り直された履歴かもしれない（空の応答は履歴の id を持たない）。
    latest.length > 0 &&
    latest[0].read.historyId === rows.rows[0]?.read.historyId;
  // 権限を失って行を消した後に読めるようになっても、前の行を戻さない。
  $effect.pre(() => {
    if (held && !current(held)) held = null;
  });
  const reads = $derived(held && current(held) ? held.rows : latest);
  const fresh = $derived(
    latest && reads && reads !== latest
      ? newEvents(
          reads.map(alarmEventIdentity),
          latest.map(alarmEventIdentity),
          ALARM_HISTORY_PAGE,
        )
      : null,
  );
  const freshText = $derived(
    !fresh || (fresh.kind === "count" && !fresh.count)
      ? ""
      : fresh.kind === "count"
        ? m.event_list_new({ count: fresh.count }, { locale: ui })
        : fresh.kind === "atLeast"
          ? m.event_list_new_at_least({ count: fresh.count }, { locale: ui })
          : m.event_list_new_unknown({}, { locale: ui }),
  );
  let scroller = $state<HTMLDivElement>();
  function scrolled() {
    if (!scroller || !source) return;
    if (scroller.scrollTop <= 0) held = null;
    else if (reads && (!held || held.owner !== source.owner))
      held = { owner: source.owner, rows: reads };
  }
  function showLatest(event: MouseEvent) {
    event.stopPropagation();
    held = null;
    if (!scroller) return;
    scroller.scrollTop = 0;
    scroller.focus({ preventScroll: true });
  }

  const rows = $derived(
    sample
      ? sampleAlarmHistory()
      : (reads ?? []).map(({ read, context, lang }) => ({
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
  {#if freshText}<button
      type="button"
      class="fresh"
      data-event-list-new
      onclick={showLatest}>{freshText}</button
    >{/if}
{/snippet}
<EventListFrame
  {shape}
  {width}
  {height}
  {sample}
  {ui}
  title={m.alarm_history_table({}, { locale: ui })}
  {brief}
  engineRow={monitoring?.engineRow ?? null}
  {notices}
  changed={[rows, freshText]}
  tab="history"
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
    onscroll={scrolled}
  />
</EventListFrame>
