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
  const unevaluated = $derived(
    current.rows.filter((row) => row.unavailable !== null).length,
  );

  /** 理由と件数も入らない枠で、代わりに出す一言（重いものを先に）。 */
  const brief = $derived.by(() => {
    if (sample) return "枠が小さすぎます";
    if (!counted) return m.event_list_brief_unmonitored({}, { locale: ui });
    if (unacked) return m.event_list_brief_unacked({}, { locale: ui });
    if (unevaluated) return m.event_list_brief_unevaluated({}, { locale: ui });
    if (current.notices.length)
      return m.event_list_brief_notice({}, { locale: ui });
    if (alarms.length) return m.event_list_brief_active({}, { locale: ui });
    return m.event_list_brief_none({}, { locale: ui });
  });

  /** 枠に合わせて縮めるときの、文字の大きさの下限（画面の単位）。設定がこれより小さければ設定のまま。 */
  const MIN_FONT = 10;
  let root = $state<HTMLDivElement>();
  let head = $state<HTMLDivElement>();
  let briefly = $state<HTMLParagraphElement>();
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
      scroller.scrollTop + scroller.clientHeight,
    );
  }
  /** 枠に収まるまで文字を縮める。下限でも収まらなければ false。 */
  function shrink(frame: HTMLElement, part: HTMLElement): boolean {
    const least = Math.min(MIN_FONT, shape.style.fontSize);
    for (
      let size = shape.style.fontSize;
      ;
      size = Math.max(size * 0.85, least)
    ) {
      part.style.fontSize = `${size}px`;
      if (
        part.offsetHeight <= frame.clientHeight &&
        part.scrollWidth <= frame.clientWidth
      )
        return true;
      if (size <= least) return false;
    }
  }
  /**
   * 理由と件数を出したうえで表の 1 行が入らない枠では、表を出さず、理由と件数を読める
   * 大きさの範囲で縮めて出す。それも入らなければ、一言（`brief`）だけを出す。
   * 行・枠・文字の大きさが変わるたびに、描く前に決め直す。
   */
  function fit() {
    const table = scroller?.querySelector("table");
    if (!root || !head || !briefly || !scroller || !table) return;
    const scroll = scroller.scrollTop;
    root.removeAttribute("data-cramped");
    root.removeAttribute("data-brief");
    head.style.fontSize = "";
    const first = table.tBodies[0]?.rows[0];
    const row = Math.min(
      first?.offsetHeight ?? 0,
      shape.style.fontSize * 3 || 0,
    );
    if (
      head.scrollWidth > root.clientWidth ||
      head.offsetHeight + (table.tHead?.offsetHeight ?? 0) + row >
        root.clientHeight
    ) {
      root.setAttribute("data-cramped", "");
      if (!shrink(root, head)) {
        root.setAttribute("data-brief", "");
        shrink(root, briefly);
      }
    } else scroller.scrollTop = scroll;
    countOutside();
  }
  $effect(() => {
    current;
    brief;
    shape.style.fontSize;
    const targets = [root, head, scroller?.querySelector("table")];
    fit();
    const observer = new ResizeObserver(fit);
    for (const target of targets) if (target) observer.observe(target);
    return () => observer.disconnect();
  });
</script>

<!-- 編集中も枠のどこでも選べるように、当たり判定の地を敷く。 -->
<rect {width} {height} fill="var(--banto-surface, #ffffff)" />
<foreignObject {width} {height} pointer-events={sample ? "none" : undefined}>
  <div
    class="event-list"
    class:live={!sample}
    bind:this={root}
    lang={ui}
    style:font-size={`${shape.style.fontSize}px`}
    style:font-family={TEXT_FONT}
    data-event-list={shape.source}
  >
    <p class="brief" bind:this={briefly} role="status" data-event-list-brief>
      {brief}
    </p>
    <div class="head" bind:this={head}>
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
        {#if current.engineRow && (unevaluated || outside)}<span
            data-event-list-last>{m.event_list_last({}, { locale: ui })}</span
          >{/if}
        {#if unevaluated}<span class="outside" data-event-list-unevaluated
            >{m.event_list_unevaluated(
              { count: unevaluated },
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
      <p class="cramped" data-event-list-cramped>
        {m.event_list_cramped({}, { locale: ui })}
      </p>
      {#if current.engineRow}
        <p class="engine" role="status" data-event-list-engine>
          {current.engineRow}
        </p>
      {/if}
      {#each current.notices as notice (notice)}
        <p role="status" data-event-list-notice>{notice}</p>
      {/each}
    </div>
    <div class="body">
      <AlarmCurrentTable
        {current}
        columns={shape.columns}
        currentLang={alarmOriginalLang()}
        locale={ui}
        part
        blink={!sample && alarmViewBlink()}
        bind:scroller
        onscroll={countOutside}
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
    flex-wrap: wrap;
    align-items: center;
    gap: 0 0.75em;
    padding: 0.25em 0.5em;
    border-bottom: 1px solid var(--banto-border, #94a3b8);
    overflow-wrap: anywhere;
  }
  .head {
    flex: none;
  }
  /* 件数と操作は折り返して残し、長い見出しを省く。 */
  strong {
    max-width: 100%;
    white-space: nowrap;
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
  .engine {
    font-weight: 700;
  }
  .body {
    flex: 1;
    min-height: 0;
  }
  /* 埋め込んだ画面と小窓は押下を受けないが、一覧の中のスクロールだけは受ける。 */
  .live .body {
    pointer-events: auto;
  }
  .cramped,
  .brief,
  .event-list:global([data-cramped]) :is(strong, .body),
  .event-list:global([data-brief]) .head {
    display: none;
  }
  .event-list:global([data-cramped]) .cramped,
  .event-list:global([data-brief]) .brief {
    display: block;
  }
  .brief {
    padding: 0 0.2em;
    font-weight: 700;
    line-height: 1.5;
    white-space: nowrap;
  }
</style>
