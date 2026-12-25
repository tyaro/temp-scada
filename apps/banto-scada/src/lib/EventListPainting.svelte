<script lang="ts">
  // 画面に置く警報の一覧。仕様: docs/design/graphics/event-list-part.md
  import AlarmCurrentTable from "./alarm-list/AlarmCurrentTable.svelte";
  import type { AlarmListCurrent } from "./alarm-list";
  import {
    alarmCurrentListOf,
    alarmOriginalLang,
    alarmViewBlink,
  } from "./alarm-view-state.svelte";
  import { outsideUnacked } from "./event-list";
  import { sampleAlarmList } from "./event-list-sample";
  import type { DisplayLocale } from "./localization.svelte";
  import { getDisplayLocale } from "./operator/shape-language";
  import * as m from "./paraglide/messages.js";
  import type { EventListShape, NavTarget } from "./project";
  import { TEXT_FONT } from "./text-layout";
  let {
    shape,
    width,
    height,
    sample = false,
    onnavigate,
  }: {
    shape: EventListShape;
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
  const current: AlarmListCurrent = $derived(
    sample ? sampleAlarmList() : alarmCurrentListOf(locale),
  );
  /**
   * 件数を言えるか。監視できていないときや、理由だけがあって行の無いとき（停止中など）は、
   * 0 件と読ませない。履歴に書けないなどの注意だけなら、行のとおりに数える。
   */
  const counted = $derived(
    !current.engineRow && (!current.notices.length || current.rows.length > 0),
  );
  const alarms = $derived(current.rows.filter((row) => row.state !== "normal"));
  const unacked = $derived(alarms.filter((row) => row.unacked).length);

  // 枠の外にある未確認の数。行・枠・文字の大きさが変わるたびと、スクロールで数え直す。
  let scroller = $state<HTMLDivElement>();
  let outside = $state(0);
  function measure() {
    const table = scroller?.querySelector("table");
    if (!scroller || !table) return;
    outside = outsideUnacked(
      [...table.querySelectorAll<HTMLElement>("[data-alarm-row]")].map(
        (row) => ({
          top: row.offsetTop,
          height: row.offsetHeight,
          unacked: row.classList.contains("unacked"),
        }),
      ),
      scroller.scrollTop + (table.tHead?.offsetHeight ?? 0),
      scroller.scrollTop + scroller.clientHeight,
    );
  }
  $effect(() => {
    current;
    const target = scroller;
    const table = target?.querySelector("table");
    if (!target || !table) return;
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(target);
    observer.observe(table);
    return () => observer.disconnect();
  });
</script>

<!-- 編集中も枠のどこでも選べるように、当たり判定の地を敷く。 -->
<rect {width} {height} fill="var(--banto-surface, #ffffff)" />
<foreignObject {width} {height} pointer-events={sample ? "none" : undefined}>
  <div
    class="event-list"
    lang={ui}
    style:font-size={`${shape.style.fontSize}px`}
    style:font-family={TEXT_FONT}
    data-event-list={shape.source}
  >
    <header>
      <strong
        data-event-list-title
        lang={shape.title?.text
          ? shape.title.textTranslations?.[ui]
            ? ui
            : alarmOriginalLang() || undefined
          : ui}
        >{shape.title?.text ||
          m.event_list_alarm_current({}, { locale: ui })}</strong
      >
      {#if sample}<span class="sample" data-event-list-sample>見本</span>{/if}
      {#if counted}<span data-event-list-count
          >{m.banner_count(
            { count: alarms.length, unacked },
            { locale: ui },
          )}</span
        >{/if}
      {#if outside && !sample}<span class="outside" data-event-list-outside
          >{m.event_list_outside({ count: outside }, { locale: ui })}</span
        >{/if}
      {#if onnavigate}<button
          type="button"
          onclick={(event) => {
            event.stopPropagation();
            onnavigate({ kind: "alarmList" });
          }}>{m.event_list_open({}, { locale: ui })}</button
        >{/if}
    </header>
    {#each current.notices as notice (notice)}
      <p role="status" data-event-list-notice>{notice}</p>
    {/each}
    <div class="body">
      <AlarmCurrentTable
        {current}
        columns={shape.columns}
        currentLang={alarmOriginalLang()}
        locale={ui}
        part
        blink={!sample && alarmViewBlink()}
        bind:scroller
        onscroll={measure}
      />
    </div>
  </div>
</foreignObject>

<style>
  .event-list {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    overflow: hidden;
    border: 1px solid var(--banto-border, #94a3b8);
    background: var(--banto-surface, #ffffff);
    color: var(--banto-text, #172846);
    line-height: 1.4;
  }
  header {
    display: flex;
    flex: none;
    align-items: center;
    gap: 0.75em;
    padding: 0.25em 0.5em;
    border-bottom: 1px solid var(--banto-border, #94a3b8);
    white-space: nowrap;
  }
  /* 件数と操作を残し、長い見出しを省く。 */
  strong {
    flex: 0 1 auto;
    min-width: 2em;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .outside {
    font-weight: 700;
  }
  .sample {
    padding: 0 0.4em;
    border: 1px dashed currentColor;
  }
  button {
    flex: none;
    margin-left: auto;
    padding: 0.1em 0.6em;
    font: inherit;
  }
  p {
    flex: none;
    margin: 0;
    padding: 0.2em 0.5em;
    border-left: 3px solid var(--banto-warning, #d97706);
  }
  .body {
    flex: 1;
    min-height: 0;
  }
</style>
