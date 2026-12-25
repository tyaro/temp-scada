<script lang="ts">
  // 画面に置く「操作履歴」の一覧。仕様: docs/design/graphics/event-list-part.md
  import { formatAlarmBannerTime } from "../alarm-banner";
  import { createEventHold } from "../event-hold.svelte";
  import { sampleOperationHistory } from "../event-list-sample";
  import { EventReadTimeout } from "../event-reader";
  import type { DisplayLocale } from "../localization.svelte";
  import { ipcErrorText } from "../operation-faceplate";
  import {
    newOperationEvents,
    OPERATION_LIST_PAGE,
    operationIdentity,
  } from "../operation-list";
  import { getDisplayLocale } from "../operator/shape-language";
  import * as m from "../paraglide/messages.js";
  import type { NavTarget, OperationHistoryShape } from "../project";
  import { TAG_HISTORY_LIMIT, type HistoryEntry } from "../tag-history";
  import { asTagoutError, tagoutErrorText } from "../tagout";
  import EventListFrame from "./EventListFrame.svelte";
  import { getOperationHistory } from "./operation-history-source.svelte";
  import OperationHistoryTable from "./OperationHistoryTable.svelte";
  let {
    shape,
    width,
    height,
    sample = false,
    onnavigate,
  }: {
    shape: OperationHistoryShape;
    width: number;
    height: number;
    sample?: boolean;
    onnavigate?: (target: NavTarget) => void;
  } = $props();

  const displayLocale = getDisplayLocale();
  const ui = $derived<DisplayLocale>(displayLocale?.() ?? "ja");
  const source = getOperationHistory();
  $effect(() => {
    if (!sample) return source?.watch();
  });

  const answer = $derived(source?.state);
  const latest = $derived(answer?.rows?.entries ?? null);
  const tagIssue = $derived(answer?.rows?.tagIssue ?? null);
  let scroller = $state<HTMLDivElement>();
  const hold = createEventHold<HistoryEntry>({
    owner: () => source?.owner,
    latest: () => latest,
    identity: operationIdentity,
    page: OPERATION_LIST_PAGE,
    // 札の履歴を読めない間は、操作の行だけで数える（消えた札の行を変化と見ない）。
    count: (shown, next, page) =>
      tagIssue
        ? newOperationEvents(
            shown.filter(({ key }) => key === "operation"),
            next,
            page,
          )
        : newOperationEvents(shown, next, page),
    scroller: () => scroller,
    locale: () => ui,
  });
  // 見ている行は動かさずに、中身（送信中 → 結果、まとめた回数）だけを新しくする。
  const entries = $derived.by(() => {
    if (sample) return sampleOperationHistory();
    if (!hold.rows || hold.rows === latest) return latest ?? [];
    const now = new Map(latest?.map((entry) => [entry.key, entry]));
    return hold.rows.map((entry) => now.get(entry.key) ?? entry);
  });

  /** 理由の文は日本語だけなので、英語ではコードを出す。 */
  const codeOf = (error: unknown) =>
    typeof error === "string" ? error : asTagoutError(error).code;
  const reason = $derived(
    !answer?.error
      ? ""
      : answer.error instanceof EventReadTimeout
        ? m.event_list_no_answer({}, { locale: ui })
        : m.event_list_operations_failed(
            {
              reason:
                ui === "ja" ? ipcErrorText(answer.error) : codeOf(answer.error),
            },
            { locale: ui },
          ),
  );
  const notices = $derived(
    sample
      ? []
      : !source
        ? [
            source === null
              ? m.event_list_operations_runtime({}, { locale: ui })
              : m.event_list_operations_unavailable({}, { locale: ui }),
          ]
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
            ...(tagIssue
              ? [
                  m.event_list_operations_tags_failed(
                    {
                      reason:
                        ui === "ja"
                          ? tagoutErrorText(asTagoutError(tagIssue.error))
                          : codeOf(tagIssue.error),
                    },
                    { locale: ui },
                  ),
                ]
              : []),
            ...(answer?.rows?.tagsTruncated
              ? [
                  m.event_list_operations_tags_truncated(
                    { count: TAG_HISTORY_LIMIT },
                    { locale: ui },
                  ),
                ]
              : []),
          ],
  );
  const brief = $derived(
    sample
      ? "枠が小さすぎます"
      : source && answer?.stale
        ? m.event_list_brief_stale({}, { locale: ui })
        : notices.length
          ? m.event_list_brief_notice({}, { locale: ui })
          : m.event_list_brief_small({}, { locale: ui }),
  );
  // 読めていない履歴があるときは「該当なし」と言わない。
  const empty = $derived(
    !source || notices.length
      ? ""
      : latest
        ? m.event_list_operations_empty({}, { locale: ui })
        : m.event_list_loading({}, { locale: ui }),
  );
</script>

{#snippet counts()}
  {#if entries.length && !sample}<span data-event-list-count
      >{m.event_list_latest({ count: entries.length }, { locale: ui })}</span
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
  title={m.event_list_operations({}, { locale: ui })}
  {brief}
  engineRow={null}
  {notices}
  changed={[entries, hold.freshText]}
  tab="operations"
  {counts}
  {scroller}
  onnavigate={source ? onnavigate : undefined}
>
  <OperationHistoryTable
    {entries}
    {empty}
    columns={shape.columns}
    locale={ui}
    part
    bind:scroller
    onscroll={hold.scrolled}
  />
</EventListFrame>
