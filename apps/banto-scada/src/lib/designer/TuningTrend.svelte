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
  import {
    TUNING_SAMPLE_MS,
    TuningCollector,
    tuningChartPens,
    tuningTrendValues,
    type TuningTrendPen,
  } from "../tuning-trend";

  /**
   * チューニングの窓の中央のトレンド（instrument-faceplate §5、#311 F6a）。
   * 上にペンの選択（チェックと色・単位）と操作のボタン。記録していない値を
   * 「開始」から窓の間だけ 1 秒ごとに貯めて描く（窓を閉じたら捨てる）。
   * 記録のペン・収集中一覧・罫線・縦軸・CSV・履歴の窓へは後の段（F6b〜）。
   */
  let {
    equipmentId,
    equipmentContext,
    pens,
  }: {
    equipmentId: string;
    equipmentContext: EquipmentContext;
    pens: readonly TuningTrendPen[];
  } = $props();

  /** 既定の表示の幅（2 分）。拡大・縮小で変わる。 */
  const DEFAULT_SPAN_MS = 2 * 60 * 1000;

  const collector = new TuningCollector();
  let collectState = $state(collector.state);
  let data = $state.raw<TrendData | null>(null);
  let count = $state(0);
  let startedMs = $state<number>();
  let nowMs = $state(Date.now());
  let spanMs = $state(DEFAULT_SPAN_MS);
  /** 手で動かした表示範囲。無ければ今を右端にして追う。 */
  let fixedRange = $state<TimeRange>();
  const range = $derived(fixedRange ?? followRange(spanMs, nowMs));

  /** 選んだペン（既定は全部）。外したペンは描かないが貯めるのは続ける。 */
  let hidden = $state<ReadonlySet<string>>(new Set());
  const chartPens = $derived(
    tuningChartPens(pens.filter((pen) => !hidden.has(pen.name))),
  );
  function toggle(name: string, shown: boolean) {
    const next = new Set(hidden);
    if (shown) next.delete(name);
    else next.add(name);
    hidden = next;
  }

  function refresh() {
    collectState = collector.state;
    data = collector.data();
    count = collector.count;
    startedMs = collector.startedMs;
  }
  function tick() {
    nowMs = Date.now();
    if (
      collector.sample(
        nowMs,
        tuningTrendValues(equipmentId, equipmentContext, pens),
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
    spanMs = next.endMs - next.startMs;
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
          {#if pen.unit}<span class="unit">{pen.unit}</span>{/if}
        </label>
      {/each}
    </fieldset>
    <div class="actions">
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
    </div>
  </div>
  <div class="chart" bind:clientHeight={chartBox}>
    <TrendChart
      label="チューニングの窓のトレンド"
      {range}
      pens={chartPens}
      {data}
      {nowMs}
      height={chartHeight}
      emptyMessage={collectState === "idle"
        ? "「開始」で、この窓を開いている間だけ値を貯めて描きます"
        : "貯めた値はありません"}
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
