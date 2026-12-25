<script lang="ts">
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import {
    alarmAckResultText,
    alarmRowSelected,
    type AlarmAckSelection,
    type AlarmListCurrent,
    type AlarmListRow,
  } from "../alarm-list";
  import type { AlarmAckResults } from "./alarm-ack.svelte";
  import EventTable from "./EventTable.svelte";

  /** 「現在」の表。行の選択と ACK の結果は `createAlarmAck` が持つ。 */
  let {
    current,
    selected,
    results,
    canAck,
    currentLang,
    locale,
    ontoggle,
  }: {
    current: AlarmListCurrent;
    selected: AlarmAckSelection;
    results: AlarmAckResults;
    canAck: boolean;
    /** 原文の言語。開いている Project と違えば分からない（空）。 */
    currentLang: DisplayLocale | "";
    locale: DisplayLocale;
    ontoggle: (row: AlarmListRow, checked: boolean) => void;
  } = $props();

  // 同じ警報が窓と画面の部品に並んでも、id が重ならないようにする。
  const uid = $props.id();
  const selectId = `${uid}-select-row`;
  /** 名前の欄の id（選択欄の読み上げ名から引く。空白を含めない）。 */
  const nameId = (id: string) => `${uid}-name-${encodeURIComponent(id)}`;
</script>

<!-- 選択欄の読み上げ名は、この操作の語と名前の欄をつなぐ（言語が別々）。 -->
<span id={selectId} hidden>{m.alarm_list_select_row({}, { locale })}</span>
<EventTable label={m.alarm_list_current_table({}, { locale })}>
  <thead>
    <tr>
      <th scope="col"
        ><span class="sr-only">{m.alarm_list_select({}, { locale })}</span></th
      >
      <th scope="col">{m.alarm_list_state({}, { locale })}</th>
      <th scope="col">{m.alarm_list_severity({}, { locale })}</th>
      <th scope="col">{m.alarm_list_occurred({}, { locale })}</th>
      <th scope="col">{m.alarm_list_name({}, { locale })}</th>
      <th scope="col">{m.alarm_list_limit({}, { locale })}</th>
      <th scope="col">{m.alarm_list_message({}, { locale })}</th>
      <th scope="col">{m.alarm_list_unavailable({}, { locale })}</th>
      <th scope="col">{m.alarm_list_ack_results({}, { locale })}</th>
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
            aria-labelledby={locale === "en"
              ? `${selectId} ${nameId(row.conditionId)}`
              : `${nameId(row.conditionId)} ${selectId}`}
            disabled={!row.unacked || !canAck}
            checked={alarmRowSelected(row, selected)}
            onchange={(event) => ontoggle(row, event.currentTarget.checked)}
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
        <td class="text" lang={row.messageLang ?? currentLang}>{row.message}</td
        >
        <td
          >{row.unavailableText}{#if row.changedWhileUnavailable}<span
              class="changed-mark"
              title={m.alarm_list_changed_title({}, { locale })}
              data-changed-while-unavailable
              >{m.alarm_list_changed_mark({}, { locale })}</span
            >{/if}</td
        >
        <td data-alarm-row-result
          >{results.has(row.conditionId)
            ? alarmAckResultText(results.get(row.conditionId)!.result, locale)
            : ""}</td
        >
      </tr>
    {:else}
      {#if !current.engineRow && !current.notices.length}
        <tr><td colspan="9">{m.alarm_list_empty({}, { locale })}</td></tr>
      {/if}
    {/each}
  </tbody>
</EventTable>

<style>
  /* 長い名前とメッセージは折り返して全文を出す。 */
  td.text {
    min-width: 8em;
    white-space: normal;
    overflow-wrap: break-word;
  }
  .changed-mark {
    margin-left: 0.4em;
    padding: 0 0.3em;
    border: 1px solid var(--banto-warning, #d97706);
    border-radius: 3px;
    font-size: 0.85em;
    white-space: nowrap;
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
