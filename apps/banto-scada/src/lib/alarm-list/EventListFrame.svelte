<script lang="ts">
  import type { Snippet } from "svelte";
  import {
    alarmOriginalLang,
    requestAlarmListTab,
  } from "../alarm-view-state.svelte";
  import type { DisplayLocale } from "../localization.svelte";
  import * as m from "../paraglide/messages.js";
  import type { EventListShape, NavTarget } from "../project";
  import { TEXT_FONT } from "../text-layout";

  /**
   * 画面に置く一覧の枠（見出し・理由・小さい枠での見せ方）。表と件数は、出すもの
   * （`source`）ごとの部品が渡す。仕様: docs/design/graphics/event-list-part.md
   */
  let {
    shape,
    width,
    height,
    sample,
    ui,
    title,
    titleLang = ui,
    brief,
    engineRow,
    notices,
    changed,
    tab,
    counts,
    actions,
    results,
    children,
    root = $bindable(),
    scroller,
    onfit,
    onnavigate,
  }: {
    shape: EventListShape;
    width: number;
    height: number;
    sample: boolean;
    /** 固定の文の言語。 */
    ui: DisplayLocale;
    /** 見出しが空のときの文。 */
    title: string;
    /** その言語。分からなければ空。 */
    titleLang?: DisplayLocale | "";
    /** 理由と件数も入らない枠で、代わりに出す一言（重いものを先に）。複数なら、間で折り返す。 */
    brief: string | readonly string[];
    engineRow: string | null;
    notices: readonly string[];
    /** 変わったら大きさを決め直すもの（行など）。 */
    changed: unknown;
    /** 「一覧を開く」で見せるもの。`operations` は操作履歴の窓、ほかはアラーム一覧のタブ。 */
    tab: string;
    counts?: Snippet;
    /** 見出しの右、「一覧を開く」の左。 */
    actions?: Snippet;
    /** ACK の結果。表が入らない枠では、下端に重ねる。 */
    results?: Snippet;
    children: Snippet;
    root?: HTMLDivElement;
    /** 表のスクロールする所（`EventTable`）。 */
    scroller?: HTMLDivElement;
    /** 大きさを決め直した後。 */
    onfit?: () => void;
    onnavigate?: (target: NavTarget) => void;
  } = $props();

  /** 枠に合わせて縮めるときの、文字の大きさの下限（画面の単位）。設定がこれより小さければ設定のまま。 */
  const MIN_FONT = 10;
  let head = $state<HTMLDivElement>();
  let briefly = $state<HTMLParagraphElement>();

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
    root.removeAttribute("data-float-results");
    head.style.fontSize = "";
    const row = Math.min(
      table.tBodies[0]?.rows[0]?.offsetHeight ?? 0,
      shape.style.fontSize * 3,
    );
    const overflows = (frame: HTMLElement, part: HTMLElement) =>
      part.scrollWidth > frame.clientWidth ||
      part.offsetHeight + (table.tHead?.offsetHeight ?? 0) + row >
        frame.clientHeight;
    // ACK の結果のせいで表が入らないなら、結果を下端に重ねて表を残す（閉じられる）。
    if (results)
      root.toggleAttribute("data-float-results", overflows(root, head));
    if (overflows(root, head)) {
      root.setAttribute("data-cramped", "");
      if (!shrink(root, head)) {
        root.setAttribute("data-brief", "");
        shrink(root, briefly);
      }
    } else if (scroller.scrollTop !== scroll) scroller.scrollTop = scroll;
    onfit?.();
  }
  $effect(() => {
    changed;
    brief;
    results;
    engineRow;
    notices;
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
      {#each [brief].flat() as part (part)}<span>{part}</span>{" "}{/each}
    </p>
    <div class="head" bind:this={head}>
      <header>
        <strong
          data-event-list-title
          lang={shape.title?.text
            ? shape.title.textTranslations?.[ui]
              ? ui
              : alarmOriginalLang() || undefined
            : titleLang}>{shape.title?.text || title}</strong
        >
        {#if sample}<span class="sample" data-event-list-sample>見本</span>{/if}
        {@render counts?.()}
        {#if actions || onnavigate}<span class="actions"
            >{@render actions?.()}{#if onnavigate}<button
                type="button"
                onclick={(event) => {
                  event.stopPropagation();
                  if (tab === "operations")
                    return onnavigate({ kind: "operationList" });
                  requestAlarmListTab(tab);
                  onnavigate({ kind: "alarmList" });
                }}>{m.event_list_open({}, { locale: ui })}</button
              >{/if}</span
          >{/if}
      </header>
      {@render results?.()}
      <p class="cramped" data-event-list-cramped>
        {m.event_list_cramped({}, { locale: ui })}
      </p>
      {#if engineRow}
        <p class="engine" role="status" data-event-list-engine>{engineRow}</p>
      {/if}
      {#each notices as notice (notice)}
        <p role="status" data-event-list-notice>{notice}</p>
      {/each}
    </div>
    <div class="body">{@render children()}</div>
  </div>
</foreignObject>

<style>
  .event-list {
    position: relative;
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
  /* 拡大した画面では、流れた行が表の上端から数ドットはみ出して描かれるので、上に重ねて隠す。 */
  .head {
    flex: none;
    z-index: 1;
    background: var(--banto-surface, #ffffff);
  }
  /* 件数と操作は折り返して残し、長い見出しを省く。 */
  strong {
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .event-list :global(.outside) {
    font-weight: 700;
  }
  .sample {
    padding: 0 0.4em;
    border: 1px dashed currentColor;
  }
  .event-list :global(button) {
    flex: none;
    padding: 0.1em 0.6em;
    font: inherit;
  }
  p {
    flex: none;
    margin: 0;
    padding: 0.2em 0.5em;
    border-left: 3px solid var(--banto-warning, #d97706);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 0.75em;
    margin-left: auto;
  }
  /* 結果が多くても表を押し出さない。 */
  .event-list :global(.results) {
    display: flex;
    align-items: start;
    gap: 0.5em;
    max-height: 4.6em;
    overflow: auto;
    padding: 0.2em 0.5em;
    border-left: 3px solid var(--banto-primary, #2563eb);
    pointer-events: auto;
  }
  .event-list:global([data-float-results]) :global(.results) {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 1;
    border-top: 1px solid var(--banto-border, #94a3b8);
    background: var(--banto-surface, #ffffff);
  }
  .event-list :global(.results button) {
    position: sticky;
    top: 0;
    margin-left: auto;
  }
  .event-list :global(ul) {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .engine {
    font-weight: 700;
  }
  .body {
    flex: 1;
    min-height: 0;
  }
  .body :global(input) {
    width: 1.1em;
    height: 1.1em;
    margin: 0;
    vertical-align: middle;
  }
  /* 埋め込んだ画面と小窓は押下を受けないが、一覧の中のスクロールだけは受ける。 */
  .live .body,
  .live :global(.fresh) {
    pointer-events: auto;
  }
  .cramped,
  .brief,
  .event-list:global([data-cramped]) :is(strong, .body),
  .event-list:global([data-cramped])
    :global(:is(.ack, [data-event-list-ack-reason])),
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
  }
  .brief span {
    display: inline-block;
    white-space: nowrap;
  }
</style>
