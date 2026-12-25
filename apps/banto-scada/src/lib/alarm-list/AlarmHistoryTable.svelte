<script lang="ts">
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import type { AlarmHistoryRow } from "../alarm-list";
  import EventTable from "./EventTable.svelte";

  /** 「履歴」の表。`loaded` は、読み終えて 0 件だったことを示すため。 */
  let {
    rows,
    loaded,
    locale,
  }: {
    rows: readonly (AlarmHistoryRow & { lang: DisplayLocale | "" })[];
    loaded: boolean;
    locale: DisplayLocale;
  } = $props();
</script>

<EventTable label={m.alarm_history_table({}, { locale })}>
  <thead>
    <tr>
      <th scope="col">{m.alarm_history_time({}, { locale })}</th>
      <th scope="col">{m.alarm_history_kind({}, { locale })}</th>
      <th scope="col">{m.alarm_history_id({}, { locale })}</th>
      <th scope="col">{m.alarm_list_name({}, { locale })}</th>
      <th scope="col">{m.alarm_list_limit({}, { locale })}</th>
      <th scope="col">{m.alarm_history_judged_limit({}, { locale })}</th>
      <th scope="col">{m.alarm_history_value({}, { locale })}</th>
      <th scope="col">{m.alarm_history_source_time({}, { locale })}</th>
      <th scope="col">{m.alarm_list_message({}, { locale })}</th>
      <th scope="col">{m.alarm_history_note({}, { locale })}</th>
    </tr>
  </thead>
  <tbody>
    {#each rows as row (row.seq)}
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
          >{#each row.noteParts as part}{#if part.recorded}<span lang=""
                >{part.text}</span
              >{:else}{part.text}{/if}{/each}</td
        >
      </tr>
    {:else}
      {#if loaded}
        <tr><td colspan="10">{m.alarm_history_empty({}, { locale })}</td></tr>
      {/if}
    {/each}
  </tbody>
</EventTable>
