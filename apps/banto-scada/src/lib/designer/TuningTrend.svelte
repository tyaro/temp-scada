<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import {
    TrendChart,
    TrendPenSwatch,
    followRange,
    type TimeRange,
    type TrendData,
  } from "@banto-industrial/trend";
  import type { EquipmentContext } from "../symbol-slots";
  import type { LiveTrendHost } from "../history/live-trend-state.svelte";
  import { livePlacementKey } from "../history/live-demand";
  import type { TrendDefinition } from "../trend-definitions";
  import {
    TUNING_HISTORY_MS,
    TUNING_SAMPLE_MS,
    TuningCollector,
    tuningChartModel,
    tuningRecordedPens,
    tuningTrendDefinition,
    tuningTrendValues,
    type TuningTrendPen,
  } from "../tuning-trend";

  /**
   * チューニングの窓の中央のトレンド（instrument-faceplate §5、#311 F6）。
   * 上にペンの選択（チェックと色・単位）と操作のボタン。記録している slot は
   * 常時表示の口（`live`）で開いたときから過去 1 時間を描いて右へ伸ばし（F6b）、
   * それ以外は「開始」から窓の間だけ 1 秒ごとに貯めて描く（F6a、窓を閉じたら捨てる）。
   * `live` が無い（編集の表示プレビュー・ブラウザ）か記録の対応が無ければ全部「この窓で収集」。
   * 収集中一覧・罫線・縦軸・CSV・履歴の窓へは後の段（F6c〜）。
   */
  let {
    equipmentId,
    equipmentContext,
    pens,
    live,
  }: {
    equipmentId: string;
    equipmentContext: EquipmentContext;
    pens: readonly TuningTrendPen[];
    /** 運転表示の常時表示の口。あれば記録している slot の過去を描く。 */
    live?: LiveTrendHost;
  } = $props();

  /** 「この窓で収集」だけのときの既定の表示の幅（2 分）。 */
  const COLLECT_SPAN_MS = 2 * 60 * 1000;

  const recorded = $derived(tuningRecordedPens(pens, live?.context));
  const collectedPens = $derived(pens.filter((pen) => !recorded.has(pen.name)));
  // 同じ中身の定義は同じ object を渡す（読取の更新ごとに作り直すと常時表示が
  // 読み直しになる）。
  let lastDefinition: { json: string; value: TrendDefinition } | undefined;
  const definition = $derived.by(() => {
    const context = live?.context;
    const next = context
      ? tuningTrendDefinition(equipmentId, pens, recorded, context)
      : undefined;
    if (!next) return undefined;
    const json = JSON.stringify(next);
    if (lastDefinition?.json !== json) lastDefinition = { json, value: next };
    return lastDefinition.value;
  });
  const liveKey = $derived(
    definition
      ? livePlacementKey(`popup:tuning/${equipmentId}`, definition.id)
      : undefined,
  );
  let plotWidth = $state(0);
  $effect(() => {
    if (!live || !definition || !liveKey || plotWidth <= 0) return;
    live.show({
      key: liveKey,
      definitionId: definition.id,
      definition,
      widthPx: Math.round(plotWidth),
    });
  });
  $effect(() => {
    const host = live;
    const key = liveKey;
    if (!host || !key) return;
    return () => host.hide(key);
  });
  const view = $derived(liveKey ? live?.views[liveKey] : undefined);

  const collector = new TuningCollector();
  let collectState = $state(collector.state);
  let collected = $state.raw<TrendData | null>(null);
  let count = $state(0);
  let startedMs = $state<number>();
  let nowMs = $state(Date.now());
  let chosenSpan = $state<number>();
  const spanMs = $derived(
    chosenSpan ?? (recorded.size ? TUNING_HISTORY_MS : COLLECT_SPAN_MS),
  );
  /** 手で動かした表示範囲。無ければ今を右端にして追う。 */
  let fixedRange = $state<TimeRange>();
  const range = $derived(fixedRange ?? followRange(spanMs, nowMs));

  /** 選んだペン（既定は全部）。外したペンは描かないが貯めるのは続ける。 */
  let hidden = $state<ReadonlySet<string>>(new Set());
  const model = $derived(
    tuningChartModel(
      pens.filter((pen) => !hidden.has(pen.name)),
      recorded,
      collected,
      view,
    ),
  );
  function toggle(name: string, shown: boolean) {
    const next = new Set(hidden);
    if (shown) next.delete(name);
    else next.add(name);
    hidden = next;
  }

  /** 記録のペンが過去だけになる理由など（常時表示と同じ文）。 */
  const notes = $derived.by(() => {
    if (!view) return [];
    const list: string[] = [];
    if (view.status !== "running" && view.reason) list.push(view.reason);
    if (view.liveError)
      list.push(
        `ライブを開始できません（${view.liveError}）。履歴だけ描きます`,
      );
    if (view.historyError)
      list.push(`履歴を取得できません（${view.historyError}）`);
    if (view.pens.some((pen) => pen.liveReason === "recorderStopped"))
      list.push("記録が止まっています。記録した過去だけ描きます");
    if (view.pens.some((pen) => pen.liveReason === "liveLimited"))
      list.push("同時に追える系列の上限を超えたので、過去だけ描きます");
    return list;
  });

  function refresh() {
    collectState = collector.state;
    collected = collector.data();
    count = collector.count;
    startedMs = collector.startedMs;
  }
  function tick() {
    nowMs = Date.now();
    if (
      collector.sample(
        nowMs,
        tuningTrendValues(equipmentId, equipmentContext, collectedPens),
        performance.now(),
      )
    )
      refresh();
  }
  let timer: ReturnType<typeof setInterval> | undefined;
  onMount(() => {
    timer = setInterval(tick, TUNING_SAMPLE_MS);
  });
  onDestroy(() => clearInterval(timer));

  function start() {
    nowMs = Date.now();
    collector.start(nowMs);
    tick();
    refresh();
  }
  function stop() {
    collector.stop();
    refresh();
  }
  function clear() {
    collector.clear();
    refresh();
  }
  function changeRange(next: TimeRange) {
    chosenSpan = next.endMs - next.startMs;
    // 右端が今の近くなら追い続け、過去へ動かしたら止めて見る。
    fixedRange = next.endMs >= Date.now() - TUNING_SAMPLE_MS ? undefined : next;
  }

  const stateText = $derived(
    { idle: "開始の前", collecting: "収集中", stopped: "停止中" }[collectState],
  );
  const timeText = (ms: number) =>
    new Date(ms).toLocaleTimeString("ja-JP", { hour12: false });
  let chartBox = $state(0);
  // 凡例と時刻の軸の分を引いた描画域の高さ。
  const chartHeight = $derived(Math.max(160, chartBox - 72));
  const emptyMessage = $derived(
    collectedPens.length && collectState === "idle"
      ? "「開始」で、この窓を開いている間だけ値を貯めて描きます"
      : recorded.size
        ? "記録した値はまだありません"
        : "貯めた値はありません",
  );
</script>

<section class="trend" aria-label="トレンド">
  <div class="toolbar">
    <fieldset class="pens">
      <legend class="visually-hidden">表示するペン</legend>
      {#each pens as pen (pen.name)}
        <label class="pen" data-tuning-pen={pen.name}>
          <input
            type="checkbox"
            checked={!hidden.has(pen.name)}
            onchange={(event) => toggle(pen.name, event.currentTarget.checked)}
          />
          <TrendPenSwatch pen={{ colorSlot: pen.colorSlot }} />
          <span>{pen.label}</span>
          <span class="source" data-tuning-pen-source
            >{recorded.has(pen.name) ? "記録" : "この窓で収集"}</span
          >
          {#if pen.unit}<span class="unit">{pen.unit}</span>{/if}
        </label>
      {/each}
    </fieldset>
    {#if collectedPens.length}<div class="actions">
        <button
          type="button"
          data-tuning-trend-start
          disabled={collectState === "collecting"}
          onclick={start}>開始</button
        >
        <button
          type="button"
          data-tuning-trend-stop
          disabled={collectState !== "collecting"}
          onclick={stop}>停止</button
        >
        <button
          type="button"
          data-tuning-trend-clear
          disabled={count === 0}
          onclick={clear}>クリア</button
        >
        {#if fixedRange}
          <button type="button" onclick={() => (fixedRange = undefined)}
            >最新へ</button
          >
        {/if}
        <span
          class="status"
          data-tuning-trend-state={collectState}
          aria-live="polite"
        >
          {stateText}{#if startedMs !== undefined}
            ・{timeText(startedMs)} から{/if}・{count} 点
        </span>
      </div>{:else if fixedRange}<div class="actions">
        <button type="button" onclick={() => (fixedRange = undefined)}
          >最新へ</button
        >
      </div>{/if}
    {#each notes as note (note)}
      <p class="note" data-tuning-trend-note>{note}</p>
    {/each}
  </div>
  <div class="chart" bind:clientHeight={chartBox}>
    <TrendChart
      label="チューニングの窓のトレンド"
      {range}
      pens={model.pens}
      data={model.data}
      {nowMs}
      height={chartHeight}
      bind:width={plotWidth}
      {emptyMessage}
      legendLabel="ペンの凡例"
      onRangeChange={changeRange}
    />
  </div>
</section>

<style>
  .trend {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--banto-border);
  }
  .toolbar {
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--banto-border);
    font-size: 0.85rem;
  }
  .pens {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .pen {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .unit {
    color: var(--banto-text-muted);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }
  .source,
  .note {
    color: var(--banto-text-muted);
    font-size: 0.8rem;
  }
  .note {
    margin: 0;
  }
  .status {
    margin-left: 6px;
    color: var(--banto-text-muted);
  }
  .chart {
    flex: 1;
    min-height: 0;
    overflow: hidden;
    padding: 4px 8px;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
