<script lang="ts" module>
  import type { AlarmCurrentColumn } from "../project";

  const ALL_COLUMNS: readonly AlarmCurrentColumn[] = [
    "state",
    "severity",
    "time",
    "name",
    "limit",
    "message",
    "unavailable",
  ];
</script>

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
  import { ALARM_SEVERITY_COLORS } from "../alarm-banner";
  import { alarmLabelText, type AlarmLabelField } from "../alarm-tables";
  import type { AlarmAckResults } from "./alarm-ack.svelte";
  import EventTable from "./EventTable.svelte";

  /** 行の選択と ACK の結果（`createAlarmAck` が持つ）。 */
  interface Selection {
    selected: AlarmAckSelection;
    results: AlarmAckResults;
    canAck: boolean;
    toggle: (row: AlarmListRow, checked: boolean) => void;
  }

  /** 「現在」の表。`ack` が無ければ、選択と結果の列を出さない。 */
  let {
    current,
    ack,
    columns = ALL_COLUMNS,
    labelFields = [],
    currentLang,
    locale,
    part = false,
    blink = false,
    scroller = $bindable(),
    onscroll,
  }: {
    current: AlarmListCurrent;
    ack?: Selection;
    columns?: readonly AlarmCurrentColumn[];
    /** 種別と区分の列。 */
    labelFields?: readonly AlarmLabelField[];
    /** 原文の言語。開いている Project と違えば分からない（空）。 */
    currentLang: DisplayLocale | "";
    locale: DisplayLocale;
    /** 画面に置く一覧。枠いっぱいに出し、状態の欄に警報の色を付ける。 */
    part?: boolean;
    /** 未確認の状態の欄を点滅させる（`part` のとき）。 */
    blink?: boolean;
    scroller?: HTMLDivElement;
    onscroll?: () => void;
  } = $props();
  // 部品では結果を表の上に並べるので、結果の列を出さない。
  const resultColumn = $derived(!!ack && !part);
  const span = $derived(
    columns.length +
      labelFields.length +
      (ack ? 1 : 0) +
      (resultColumn ? 1 : 0),
  );

  // 部品では評価不能の列を選ばなくても、状態の欄に必ず文字で出す。
  const inlineUnavailable = $derived(part && !columns.includes("unavailable"));

  /** 帯と同じ配色。Normal で評価不能なだけの行には色を付けない。 */
  function stateStyle(row: AlarmListRow): string | undefined {
    if (!part || row.state === "normal") return undefined;
    const color = ALARM_SEVERITY_COLORS[row.severity];
    return row.state === "returnedUnacked"
      ? `background:#f9fafb;color:${color.strong}`
      : `background:${color.fill};color:${color.text}`;
  }
  function heading(column: AlarmCurrentColumn): string {
    switch (column) {
      case "state":
        return m.alarm_list_state({}, { locale });
      case "severity":
        return m.alarm_list_severity({}, { locale });
      case "time":
        return m.alarm_list_occurred({}, { locale });
      case "name":
        return m.alarm_list_name({}, { locale });
      case "limit":
        return m.alarm_list_limit({}, { locale });
      case "message":
        return m.alarm_list_message({}, { locale });
      case "unavailable":
        return m.alarm_list_unavailable({}, { locale });
    }
  }

  // 同じ警報が窓と画面の部品に並んでも、id が重ならないようにする。
  const uid = $props.id();
  const selectId = `${uid}-select-row`;
  /** 名前の欄の id（選択欄の読み上げ名から引く。空白を含めない）。 */
  const nameId = (id: string) => `${uid}-name-${encodeURIComponent(id)}`;
</script>

{#snippet changed(row: AlarmListRow)}
  {#if row.changedWhileUnavailable}<span
      class="changed-mark"
      title={m.alarm_list_changed_title({}, { locale })}
      data-changed-while-unavailable
      >{m.alarm_list_changed_mark({}, { locale })}</span
    >{/if}
{/snippet}

{#if ack}
  <!-- 選択欄の読み上げ名は、この操作の語と名前の欄をつなぐ（言語が別々）。 -->
  <span id={selectId} hidden>{m.alarm_list_select_row({}, { locale })}</span>
{/if}
<EventTable
  label={m.alarm_list_current_table({}, { locale })}
  fill={part}
  bind:scroller
  {onscroll}
>
  <thead>
    <tr>
      {#if ack}<th scope="col"
          ><span class="sr-only">{m.alarm_list_select({}, { locale })}</span
          ></th
        >{/if}
      {#each columns as column (column)}<th scope="col">{heading(column)}</th
        >{/each}
      {#each labelFields as field (field.key)}<th
          scope="col"
          lang={field.name === null ? locale : field.lang}
          >{field.name ?? m.alarm_label_class({}, { locale })}</th
        >{/each}
      {#if resultColumn}<th scope="col"
          >{m.alarm_list_ack_results({}, { locale })}</th
        >{/if}
    </tr>
  </thead>
  <tbody>
    <!-- 部品では、スクロールしても隠れない所（EventListPainting）に出す。 -->
    {#if current.engineRow && !part}
      <tr class="engine" data-alarm-engine-row>
        {#if ack}<td></td>{/if}
        <td colspan={ack ? span - 1 : span}>{current.engineRow}</td>
      </tr>
    {/if}
    {#each current.rows as row (row.conditionId)}
      <tr
        data-alarm-row={row.conditionId}
        data-alarm-state={row.state}
        class:unacked={row.unacked}
      >
        {#if ack}<td
            ><input
              type="checkbox"
              aria-labelledby={locale === "en"
                ? `${selectId} ${nameId(row.conditionId)}`
                : `${nameId(row.conditionId)} ${selectId}`}
              disabled={!row.unacked || !ack.canAck}
              checked={alarmRowSelected(row, ack.selected)}
              onchange={(event) => ack.toggle(row, event.currentTarget.checked)}
            /></td
          >{/if}
        {#each columns as column (column)}
          {#if column === "state"}
            <td
              class="state"
              class:blink={blink && row.unacked}
              style={stateStyle(row)}
              >{#if !part || row.unavailable === null}{row.stateText}{:else}<!-- 正常のまま評価不能なら「正常」とは言わない。 -->{row.state ===
                "normal"
                  ? ""
                  : `${row.stateText} / `}<span data-row-unavailable
                  >{inlineUnavailable
                    ? row.unavailableText
                    : m.alarm_list_unavailable({}, { locale })}</span
                >{#if inlineUnavailable}{@render changed(row)}{/if}{/if}</td
            >
          {:else if column === "severity"}
            <td>{row.severityText}</td>
          {:else if column === "time"}
            <td>{row.time}</td>
          {:else if column === "name"}
            <td
              class="text"
              id={nameId(row.conditionId)}
              lang={row.nameLang ?? currentLang}>{row.name}</td
            >
          {:else if column === "limit"}
            <td>{row.limitLabel ?? ""}</td>
          {:else if column === "message"}
            <td class="text" lang={row.messageLang ?? currentLang}
              >{row.message}</td
            >
          {:else}
            <td>{row.unavailableText}{@render changed(row)}</td>
          {/if}
        {/each}
        {#each labelFields as field (field.key)}
          {@const shown = alarmLabelText(field, row.labels)}
          <td lang={shown.lang} data-alarm-label={field.key}>{shown.text}</td>
        {/each}
        {#if ack && resultColumn}<td data-alarm-row-result
            >{ack.results.has(row.conditionId)
              ? alarmAckResultText(
                  ack.results.get(row.conditionId)!.result,
                  locale,
                )
              : ""}</td
          >{/if}
      </tr>
    {:else}
      {#if !current.engineRow && !current.notices.length}
        <tr><td colspan={span}>{m.alarm_list_empty({}, { locale })}</td></tr>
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
  .blink {
    animation: event-list-blink 1s steps(1, end) infinite;
  }
  @keyframes event-list-blink {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .blink {
      animation: none;
    }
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
