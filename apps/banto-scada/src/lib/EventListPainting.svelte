<script lang="ts">
  // 画面に置く警報の一覧。仕様: docs/design/graphics/event-list-part.md
  import AlarmCurrentTable from "./alarm-list/AlarmCurrentTable.svelte";
  import {
    alarmAckRefusalText,
    alarmAckResultText,
    type AlarmListCurrent,
  } from "./alarm-list";
  import { createAlarmAck } from "./alarm-list/alarm-ack.svelte";
  import {
    alarmAckScope,
    getAlarmAckHost,
    NO_ALARM_SESSION,
  } from "./alarm-list/alarm-ack-host";
  import { alarmServerAckRefusalText } from "./alarm-server-session";
  import {
    alarmCurrentListOf,
    alarmOriginalLang,
    alarmViewProjectId,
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

  // 窓を開ける所（編集中・埋め込み・小窓・ブラウザの運転端末のほか）でだけ ACK できる。
  const host = getAlarmAckHost();
  const ackable = $derived(
    !!shape.ack && !sample && !!onnavigate && !!host?.feed()?.ack,
  );
  const ack = createAlarmAck({
    // 窓やメニューを開いている間は `onnavigate` が外れるが、選択と結果は残す。
    open: () => !!shape.ack && !sample,
    feed: () => host?.feed(),
    snapshot: () => host?.snapshot() ?? null,
    ready: () => ackable && host?.snapshotCurrent() === true,
    current: () => current,
    currentLang: alarmOriginalLang,
    sessionView: NO_ALARM_SESSION,
    allowScadaAck: () => host?.allowScadaAck() === true,
    ackGeneration: () => host?.ackGeneration(),
    onrefresh: () => host?.onrefresh(),
    scope: () => (host ? alarmAckScope(host, alarmViewProjectId()) : null),
  });
  /** 表に選択の欄を出す。見本では押せない形だけを出す。 */
  const selection = $derived(
    sample
      ? shape.ack
        ? {
            selected: new Map(),
            results: new Map(),
            canAck: false,
            toggle: () => {},
          }
        : undefined
      : ackable && ack.step === "send"
        ? ack
        : undefined,
  );
  /** 別の人のログインが警報サーバーにあるときは、窓で確かめて送る。 */
  const issueText = $derived(
    !ack.issue
      ? ""
      : ack.issue.reason === "alarm_session_changed"
        ? m.event_list_ack_in_list({}, { locale: ui })
        : ack.issue.server
          ? alarmServerAckRefusalText(ack.issue.reason, ui)
          : alarmAckRefusalText(ack.issue.reason, ui),
  );
  function sendAck(event: MouseEvent) {
    event.stopPropagation();
    // 選択の欄を出していない所と、表を出せない枠では送らない。
    if (selection !== ack || root?.hasAttribute("data-cramped")) return;
    void ack.send(false);
  }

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
      scroller.scrollTop +
        scroller.clientHeight -
        // 下端に重ねた ACK の結果に隠れる分。
        (root.hasAttribute("data-float-results")
          ? (root.querySelector<HTMLElement>(".results")?.offsetHeight ?? 0)
          : 0),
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
    if (ack.results.size || ack.issue)
      root.toggleAttribute("data-float-results", overflows(root, head));
    if (overflows(root, head)) {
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
        {#if selection}<button
            type="button"
            class="ack"
            disabled={!selection.canAck || !ack.selectedTargets.length}
            data-event-list-ack
            onclick={sendAck}
            >{ack.selectedTargets.length
              ? m.event_list_ack(
                  { count: ack.selectedTargets.length },
                  { locale: ui },
                )
              : m.alarm_list_ack_selected({}, { locale: ui })}</button
          >{:else if ackable}<span data-event-list-ack-reason
            >{ack.step === "denied"
              ? m.alarm_list_ack_denied({}, { locale: ui })
              : m.event_list_ack_in_list({}, { locale: ui })}</span
          >{/if}
        {#if onnavigate}<button
            type="button"
            onclick={(event) => {
              event.stopPropagation();
              onnavigate({ kind: "alarmList" });
            }}>{m.event_list_open({}, { locale: ui })}</button
          >{/if}
      </header>
      {#if ackable && (issueText || ack.results.size)}
        <div class="results" data-event-list-results>
          {#if issueText}<span role="alert">{issueText}</span>{/if}
          {#if ack.results.size}
            <ul aria-label={m.alarm_list_ack_results({}, { locale: ui })}>
              {#each [...ack.results] as [id, { name, nameLang, result }] (id)}
                <li data-ack-result={result.kind}>
                  <span lang={nameLang || undefined}>{name}</span>: {alarmAckResultText(
                    result,
                    ui,
                  )}
                </li>
              {/each}
            </ul>
          {/if}
          <button
            type="button"
            onclick={(event) => {
              event.stopPropagation();
              ack.dismiss();
            }}>{m.bar_close({}, { locale: ui })}</button
          >
        </div>
      {/if}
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
        ack={selection}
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
    padding: 0.1em 0.6em;
    font: inherit;
  }
  p {
    flex: none;
    margin: 0;
    padding: 0.2em 0.5em;
    border-left: 3px solid var(--banto-warning, #d97706);
  }
  .ack,
  [data-event-list-ack-reason] {
    margin-left: auto;
  }
  header > button:only-of-type {
    margin-left: auto;
  }
  /* 結果が多くても表を押し出さない。 */
  .results {
    display: flex;
    align-items: start;
    gap: 0.5em;
    max-height: 4.6em;
    overflow: auto;
    padding: 0.2em 0.5em;
    border-left: 3px solid var(--banto-primary, #2563eb);
    pointer-events: auto;
  }
  .event-list:global([data-float-results]) .results {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 1;
    border-top: 1px solid var(--banto-border, #94a3b8);
    background: var(--banto-surface, #ffffff);
  }
  .results button {
    position: sticky;
    top: 0;
    margin-left: auto;
  }
  ul {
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
  .live .body {
    pointer-events: auto;
  }
  .cramped,
  .brief,
  .event-list:global([data-cramped])
    :is(strong, .body, .ack, [data-event-list-ack-reason]),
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
