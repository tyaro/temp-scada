<script lang="ts" module>
  import type { AlarmHistoryColumn } from "../project";

  const ALL_COLUMNS: readonly AlarmHistoryColumn[] = [
    "time",
    "kind",
    "alarmId",
    "name",
    "limit",
    "judgedLimit",
    "value",
    "sourceTime",
    "message",
    "note",
  ];
</script>

<script lang="ts">
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import type { AlarmHistoryRow } from "../alarm-list";
  import { alarmLabelText, type AlarmLabelField } from "../alarm-tables";
  import EventTable from "./EventTable.svelte";

  /** 「履歴」の表（窓と、画面に置く一覧）。 */
  let {
    rows,
    empty,
    columns = ALL_COLUMNS,
    labelFields = [],
    labelLang = "",
    unacked,
    onopencurrent,
    currentTab = "",
    locale,
    part = false,
    scroller = $bindable(),
    onscroll,
  }: {
    rows: readonly (AlarmHistoryRow & { lang: DisplayLocale | "" })[];
    /** 行が無いときの文。空なら出さない（読み終えていないなど）。 */
    empty: string;
    columns?: readonly AlarmHistoryColumn[];
    /** 種別と区分の列と、その名前の言語。 */
    labelFields?: readonly AlarmLabelField[];
    labelLang?: DisplayLocale | "";
    /** 今も未確認の警報の id。その行に「現在（すべて）で開く」を出す。 */
    unacked?: ReadonlySet<string>;
    onopencurrent?: (alarmId: string) => void;
    /** 移る先のタブの名前。 */
    currentTab?: string;
    locale: DisplayLocale;
    /** 画面に置く一覧。枠いっぱいに出す。 */
    part?: boolean;
    scroller?: HTMLDivElement;
    onscroll?: () => void;
  } = $props();
  const headings = $derived<Record<AlarmHistoryColumn, string>>({
    time: m.alarm_history_time({}, { locale }),
    kind: m.alarm_history_kind({}, { locale }),
    alarmId: m.alarm_history_id({}, { locale }),
    name: m.alarm_list_name({}, { locale }),
    limit: m.alarm_list_limit({}, { locale }),
    judgedLimit: m.alarm_history_judged_limit({}, { locale }),
    value: m.alarm_history_value({}, { locale }),
    sourceTime: m.alarm_history_source_time({}, { locale }),
    message: m.alarm_list_message({}, { locale }),
    note: m.alarm_history_note({}, { locale }),
  });
  const TEXT = {
    time: "time",
    kind: "kindText",
    alarmId: "alarmId",
    limit: "limitLabel",
    judgedLimit: "limit",
    value: "value",
    sourceTime: "sourceTime",
  } as const;
</script>

<EventTable
  label={m.alarm_history_table({}, { locale })}
  fill={part}
  bind:scroller
  {onscroll}
>
  <thead>
    <tr>
      {#each columns as column (column)}<th scope="col">{headings[column]}</th
        >{/each}
      {#each labelFields as field (field.key)}<th
          scope="col"
          lang={field.name === null ? locale : labelLang}
          >{field.name ?? m.alarm_label_class({}, { locale })}</th
        >{/each}
    </tr>
  </thead>
  <tbody>
    {#each rows as row (row.seq)}
      <tr data-alarm-event={row.seq}>
        {#each columns as column (column)}
          {#if column === "name" || column === "message"}
            <td class:text={part} lang={row.lang}>{row[column]}</td>
          {:else if column === "note"}
            <td class:text={part}
              >{#each row.noteParts as note}{#if note.recorded}<span lang=""
                    >{note.text}</span
                  >{:else}{note.text}{/if}{/each}{#if onopencurrent && !row.otherProject && unacked?.has(row.alarmId)}
                <button
                  type="button"
                  class="open"
                  onclick={() => onopencurrent(row.alarmId)}
                  >{m.alarm_list_open_current(
                    { tab: currentTab },
                    { locale },
                  )}</button
                >{/if}</td
            >
          {:else}
            <td>{row[TEXT[column]]}</td>
          {/if}
        {/each}
        {#each labelFields as field (field.key)}
          <td lang={labelLang} data-alarm-label={field.key}
            >{alarmLabelText(field, row.labels, row.otherProject)}</td
          >
        {/each}
      </tr>
    {:else}
      {#if empty}
        <tr><td colspan={columns.length + labelFields.length}>{empty}</td></tr>
      {/if}
    {/each}
  </tbody>
</EventTable>

<style>
  /* 長い名前とメッセージは折り返して全文を出す。 */
  .text {
    min-width: 8em;
    white-space: normal;
    overflow-wrap: break-word;
  }
</style>
