<script lang="ts" module>
  import type { OperationHistoryColumn } from "../project";

  const ALL_COLUMNS: readonly OperationHistoryColumn[] = [
    "time",
    "user",
    "terminal",
    "equipment",
    "operation",
    "value",
    "outcome",
    "reason",
    "repeat",
    "duration",
    "auditId",
  ];
</script>

<script lang="ts">
  import type { DisplayLocale } from "../localization.svelte";
  import * as m from "../paraglide/messages.js";
  import type { HistoryEntry } from "../tag-history";
  import EventTable from "./EventTable.svelte";

  /** 操作と札の行の表（操作履歴の窓と、画面に置く一覧）。行の文は日本語だけ。 */
  let {
    entries,
    empty,
    columns = ALL_COLUMNS,
    locale,
    part = false,
    scroller = $bindable(),
    onscroll,
  }: {
    entries: readonly HistoryEntry[];
    /** 行が無いときの文。空なら出さない（読み終えていないなど）。 */
    empty: string;
    columns?: readonly OperationHistoryColumn[];
    /** 見出しの言語。 */
    locale: DisplayLocale;
    /** 画面に置く一覧。枠いっぱいに出す。 */
    part?: boolean;
    scroller?: HTMLDivElement;
    onscroll?: () => void;
  } = $props();
  const headings = $derived<Record<OperationHistoryColumn, string>>({
    time: m.operation_history_time({}, { locale }),
    user: m.operation_history_user({}, { locale }),
    terminal: m.operation_history_terminal({}, { locale }),
    equipment: m.operation_history_equipment({}, { locale }),
    operation: m.operation_history_operation({}, { locale }),
    value: m.operation_history_value({}, { locale }),
    outcome: m.operation_history_outcome({}, { locale }),
    reason: m.operation_history_reason({}, { locale }),
    repeat: m.operation_history_repeat({}, { locale }),
    duration: m.operation_history_duration({}, { locale }),
    auditId: m.operation_history_audit({}, { locale }),
  });
  const textOf = (entry: HistoryEntry, column: OperationHistoryColumn) =>
    column !== "terminal"
      ? entry.line[column]
      : entry.kind === "tag"
        ? entry.line.terminal
        : "";
</script>

<EventTable
  label={m.event_list_operations({}, { locale })}
  fill={part}
  bind:scroller
  {onscroll}
>
  <thead>
    <tr>
      {#each columns as column (column)}<th scope="col">{headings[column]}</th
        >{/each}
    </tr>
  </thead>
  <tbody>
    {#each entries as entry (entry.key)}
      {@const tag = entry.kind === "tag"}
      <tr
        class:tag-row={tag}
        data-operation-history-row={tag ? undefined : entry.line.seq}
        data-operation-history-tag-row={tag ? entry.line.seq : undefined}
      >
        {#each columns as column (column)}
          <td
            lang="ja"
            class:text={column === "reason" && (part || tag)}
            data-operation-history-outcome-text={column === "outcome"
              ? ""
              : undefined}
            data-operation-history-repeat={column === "repeat" ? "" : undefined}
            >{textOf(entry, column)}</td
          >
        {/each}
      </tr>
    {:else}
      {#if empty}
        <tr data-operation-history-empty
          ><td colspan={columns.length}>{empty}</td></tr
        >
      {/if}
    {/each}
  </tbody>
</EventTable>

<style>
  /* 札の行: 区分の列の「札: …」の文字に加え、左の線で分ける。 */
  .tag-row td:first-child {
    border-left: 3px solid var(--banto-warning, #d97706);
  }
  /* 長い理由は折り返して全文を出す。 */
  .text {
    min-width: 12em;
    white-space: normal;
    overflow-wrap: break-word;
  }
</style>
