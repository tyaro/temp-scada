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
    tuningAxisRange,
    withTuningAxes,
    type TuningAxisRange,
    type TuningTrendPen,
  } from "../tuning-trend";
  import { tuningCollections } from "../tuning-collections.svelte";
  import {
    TUNING_CSV_FALLBACK_PERIOD_MS,
    TUNING_CSV_MAX_POINTS,
    tuningCsv,
    tuningCsvChunks,
    tuningCsvFileName,
    tuningCsvHasPoints,
    tuningCsvPointOfSample,
    tuningCsvReadSplitting,
    type TuningCsvPoint,
  } from "../tuning-trend-csv";
  import { parseHistoryContract } from "../history-contract";
  import { downloadBlob } from "../download";

  /**
   * チューニングの窓の中央のトレンド（instrument-faceplate §5、#311 F6）。
   * 上にペンの選択（チェックと色・単位）と操作のボタン。記録している slot は
   * 常時表示の口（`live`）で開いたときから過去 1 時間を描いて右へ伸ばし（F6b）、
   * それ以外は「開始」から窓の間だけ 1 秒ごとに貯めて描く（F6a、窓を閉じたら捨てる）。
   * `live` が無い（編集の表示プレビュー・ブラウザ）か記録の対応が無ければ全部「この窓で収集」。
   * 「縦軸」で各ペンの最小・最大を手で変え、「収集中一覧」でいま収集している窓を
   * 前面化・停止できる（F6c）。「罫線間隔」で時刻の罫線を自動・1 分・5 分・10 分から
   * 選ぶ（部品の `timeStepMs`、trend-v0.3.0）。「CSV 出力」で描いている範囲を書き出す（F6d1）。
   */
  let {
    equipmentId,
    equipmentContext,
    pens,
    live,
    onfront,
  }: {
    equipmentId: string;
    equipmentContext: EquipmentContext;
    pens: readonly TuningTrendPen[];
    /** 運転表示の常時表示の口。あれば記録している slot の過去を描く。 */
    live?: LiveTrendHost;
    /** この窓を前面へ出す（収集中一覧から）。 */
    onfront?: () => void;
  } = $props();
  const uid = $props.id();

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
  const visiblePens = $derived(pens.filter((pen) => !hidden.has(pen.name)));
  /** 手で変えた縦軸（窓の間だけ）。 */
  let axes = $state.raw<ReadonlyMap<string, TuningAxisRange>>(new Map());
  const model = $derived(
    tuningChartModel(
      withTuningAxes(visiblePens, axes),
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

  const title = $derived.by(() => {
    const equipment = equipmentContext.equipment?.find(
      (item) => item.id === equipmentId,
    );
    return equipment ? `${equipment.code} · ${equipment.name}` : equipmentId;
  });
  function refresh() {
    collectState = collector.state;
    collected = collector.data();
    count = collector.count;
    startedMs = collector.startedMs;
    if (collector.state === "collecting" && collector.startedMs !== undefined)
      tuningCollections.put({
        key: uid,
        equipmentId,
        title,
        startedMs: collector.startedMs,
        count: collector.count,
        stop,
        front: () => onfront?.(),
      });
    else tuningCollections.remove(uid);
  }
  function tick() {
    nowMs = Date.now();
    // 窓で集める slot が無くなった（記録の対応が後から届き、全部記録のペンに
    // なった）ら、点の増えない収集を続けず止める（一覧からも外れる）。
    if (!collectedPens.length && collector.state === "collecting") {
      collector.stop();
      refresh();
      return;
    }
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
  onDestroy(() => {
    clearInterval(timer);
    tuningCollections.remove(uid);
  });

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

  /** 「縦軸」の欄: ペンごとの最小・最大の下書きと誤り。 */
  /** 時刻の罫線の間隔（null は自動、窓の間だけ）。 */
  const TIME_STEPS: readonly { label: string; ms: number | null }[] = [
    { label: "自動", ms: null },
    { label: "1 分", ms: 60_000 },
    { label: "5 分", ms: 300_000 },
    { label: "10 分", ms: 600_000 },
  ];
  let timeStepMs = $state<number | null>(null);
  /** 選んだ間隔では罫線が細かすぎて部品が自動に戻したとき。 */
  let timeStepDense = $state(false);
  function timeGrid(grid: {
    requestedStepMs: number | null;
    fallback: string | null;
  }) {
    timeStepDense =
      grid.requestedStepMs !== null && grid.fallback === "too-dense";
  }
  let axisOpen = $state(false);
  let axisDraft = $state<Record<string, { min: string; max: string }>>({});
  let axisError = $state<string>();
  function openAxes() {
    axisOpen = !axisOpen;
    if (!axisOpen) return;
    axisError = undefined;
    axisDraft = Object.fromEntries(
      pens.map((pen) => {
        const axis = axes.get(pen.name) ?? { min: pen.min, max: pen.max };
        return [pen.name, { min: String(axis.min), max: String(axis.max) }];
      }),
    );
  }
  function applyAxes(event: SubmitEvent) {
    event.preventDefault();
    const next = new Map<string, TuningAxisRange>();
    for (const pen of pens) {
      const draft = axisDraft[pen.name];
      if (!draft) continue;
      const range = tuningAxisRange(draft.min, draft.max);
      if (typeof range === "string") {
        axisError = `${pen.label}: ${range}`;
        return;
      }
      if (range.min !== pen.min || range.max !== pen.max)
        next.set(pen.name, range);
    }
    axes = next;
    axisError = undefined;
    axisOpen = false;
  }
  function resetAxes() {
    axes = new Map();
    axisError = undefined;
    axisOpen = false;
  }

  /** 「CSV 出力」: 窓で集めた点と、記録のペンを履歴から読み直した点を書き出す。 */
  let csvBusy = $state(false);
  let csvError = $state<string>();
  let csvAbort: AbortController | undefined;
  let csvRequests = 0;
  /** CSV の読みの待ち行列の鍵（窓ごと）。窓を閉じたら外す（空の行列を残さない）。 */
  const csvKey = `tuning-csv:${uid}`;
  onDestroy(() => {
    csvAbort?.abort();
    live?.retireRead(csvKey);
  });
  const collectedPoints = (): Map<string, TuningCsvPoint[]> =>
    new Map(
      collectedPens.map((pen) => [
        pen.name,
        collector
          .samples(pen.name)
          .map((s) => ({ tMs: s.tMs, value: s.value, quality: null })),
      ]),
    );
  // 描いている範囲に点がある（記録のペンは読み直すまで分からないので、あれば使える）。
  const csvReady = $derived(
    visiblePens.some((pen) => recorded.has(pen.name)) ||
      tuningCsvHasPoints(
        visiblePens.filter((pen) => !recorded.has(pen.name)),
        range,
        // collected を依存に入れて、点が増えたら再計算する。
        collected ? collectedPoints() : new Map(),
      ),
  );
  async function exportCsv() {
    if (csvBusy) return;
    const shown = [...visiblePens];
    // 読む間に context が変わっても（再取得で一時的に空になる）、押したときの
    // 記録の対応で読む。
    const mapping = new Map(recorded);
    const at = {
      startMs: Math.floor(range.startMs),
      endMs: Math.ceil(range.endMs),
    };
    const points = collectedPoints();
    const host = live;
    const periods = new Map(
      host?.context?.series.map((row) => [
        row.seriesId,
        row.live?.periodMs ?? TUNING_CSV_FALLBACK_PERIOD_MS,
      ]) ?? [],
    );
    const controller = new AbortController();
    csvAbort = controller;
    csvBusy = true;
    csvError = undefined;
    try {
      for (const pen of shown) {
        const seriesId = mapping.get(pen.name);
        if (seriesId === undefined) continue;
        if (!host) throw Error("no host");
        const rows: TuningCsvPoint[] = [];
        for (const chunk of tuningCsvChunks(at, periods.get(seriesId))) {
          // 周期は今の記録のもの（無ければ 1 秒）なので、昔の区間がより細かく
          // 記録されていて上限を超えたら、区間を分けて読み直す。
          const read = await tuningCsvReadSplitting(chunk, async (part) => {
            const query = parseHistoryContract({
              version: 1,
              kind: "query",
              requestId: `tuning-csv-${uid}-${++csvRequests}`,
              seriesIds: [seriesId],
              fromMs: part.fromMs,
              toMs: part.toMs,
              mode: "raw",
              maxPointsPerSeries: TUNING_CSV_MAX_POINTS,
            });
            if (query.kind !== "query") throw Error("query");
            const result = await host.read(csvKey, query, controller.signal);
            const row = result.series.find(
              (item) => item.seriesId === seriesId,
            );
            if (result.status !== "ready" || !row || row.status !== "ready")
              throw Error("not ready");
            // 区間（segment）が変わっても 1 本の列にまとめる。
            return row.raw.map(tuningCsvPointOfSample);
          });
          rows.push(...read);
        }
        points.set(pen.name, rows);
      }
      if (controller.signal.aborted) return;
      const csv = tuningCsv(shown, at, points);
      downloadBlob(
        new Blob([csv], { type: "text/csv;charset=utf-8" }),
        tuningCsvFileName(equipmentId, Date.now()),
      );
    } catch (error) {
      if (controller.signal.aborted) return;
      csvError = "CSV を書き出せませんでした（履歴を読めませんでした）";
      void error;
    } finally {
      if (csvAbort === controller) {
        csvAbort = undefined;
        csvBusy = false;
      }
    }
  }
  let listOpen = $state(false);
  const collections = $derived(tuningCollections.entries);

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
    <div class="actions">
      {#if collectedPens.length}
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
      {/if}
      {#if fixedRange}
        <button type="button" onclick={() => (fixedRange = undefined)}
          >最新へ</button
        >
      {/if}
      <label class="step">
        罫線間隔
        <select
          data-tuning-time-step
          value={String(timeStepMs)}
          onchange={(event) => {
            const value = event.currentTarget.value;
            timeStepMs = value === "null" ? null : Number(value);
            if (timeStepMs === null) timeStepDense = false;
          }}
        >
          {#each TIME_STEPS as step (step.label)}
            <option value={String(step.ms)}>{step.label}</option>
          {/each}
        </select>
      </label>
      <button
        type="button"
        aria-expanded={axisOpen}
        aria-controls={`${uid}-axes`}
        data-tuning-axes-toggle
        onclick={openAxes}>縦軸{axes.size ? "（変更あり）" : ""}</button
      >
      <button
        type="button"
        data-tuning-trend-csv
        disabled={csvBusy || !csvReady}
        onclick={exportCsv}>{csvBusy ? "読込中" : "CSV 出力"}</button
      >
      <button
        type="button"
        aria-expanded={listOpen}
        aria-controls={`${uid}-collections`}
        data-tuning-collections-toggle
        onclick={() => (listOpen = !listOpen)}
        >収集中一覧（{collections.length}）</button
      >
      {#if collectedPens.length}
        <span
          class="status"
          data-tuning-trend-state={collectState}
          aria-live="polite"
        >
          {stateText}{#if startedMs !== undefined}
            ・{timeText(startedMs)} から{/if}・{count} 点
        </span>
      {/if}
    </div>
    {#if csvError}<p class="error" role="alert">{csvError}</p>{/if}
    {#if axisOpen}
      <form
        class="axes"
        id={`${uid}-axes`}
        aria-label="縦軸スケール"
        onsubmit={applyAxes}
      >
        {#each pens as pen (pen.name)}
          {#if axisDraft[pen.name]}
            <div class="axis" data-tuning-axis={pen.name}>
              <span class="axis-label">{pen.label}</span>
              <label
                >最小 <input
                  type="text"
                  inputmode="decimal"
                  aria-label={`${pen.label}の最小`}
                  bind:value={axisDraft[pen.name].min}
                /></label
              >
              <label
                >最大 <input
                  type="text"
                  inputmode="decimal"
                  aria-label={`${pen.label}の最大`}
                  bind:value={axisDraft[pen.name].max}
                /></label
              >
              {#if pen.unit}<span class="unit">{pen.unit}</span>{/if}
            </div>
          {/if}
        {/each}
        {#if axisError}<p class="error" role="alert">{axisError}</p>{/if}
        <div class="axis-actions">
          <button type="submit">適用</button>
          <button type="button" onclick={resetAxes}>既定に戻す</button>
        </div>
      </form>
    {/if}
    {#if listOpen}
      <section
        class="collections"
        id={`${uid}-collections`}
        aria-label="収集中一覧"
      >
        {#if collections.length}
          <table>
            <thead>
              <tr>
                <th scope="col">機器</th>
                <th scope="col">開始</th>
                <th scope="col">点数</th>
                <th scope="col"><span class="visually-hidden">操作</span></th>
              </tr>
            </thead>
            <tbody>
              {#each collections as entry (entry.key)}
                <tr data-tuning-collection={entry.equipmentId}>
                  <td>{entry.title}</td>
                  <td>{timeText(entry.startedMs)}</td>
                  <td class="count">{entry.count}</td>
                  <td>
                    <button type="button" onclick={() => entry.front()}
                      >前面へ</button
                    >
                    <button type="button" onclick={() => entry.stop()}
                      >停止</button
                    >
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {:else}
          <p class="note">いま収集している窓はありません。</p>
        {/if}
      </section>
    {/if}
    {#if model.owners.unscaled}
      <p class="note" data-tuning-axis-owners>
        左の目盛は {model.owners.left}、右の目盛は {model.owners
          .right}。目盛なしのペンはそれぞれの範囲で描くので、図を指して凡例に出る実値で読んでください。
      </p>
    {/if}
    {#if timeStepDense}
      <p class="note" data-tuning-time-step-dense>
        表示の範囲が長く、選んだ罫線間隔では細かすぎるので、自動の間隔で描いています。
      </p>
    {/if}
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
      {timeStepMs}
      onTimeGrid={timeGrid}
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
  .step {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .note {
    color: var(--banto-text-muted);
    font-size: 0.8rem;
  }
  .note {
    margin: 0;
  }
  .axes,
  .collections {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 6px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  .axis {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .axis-label {
    min-width: 4em;
    font-weight: 600;
  }
  .axis input {
    width: 6em;
    text-align: right;
    font: inherit;
  }
  .axis-actions {
    display: flex;
    gap: 4px;
  }
  .error {
    margin: 0;
    color: var(--banto-danger, var(--banto-text));
  }
  .collections table {
    border-collapse: collapse;
  }
  .collections th,
  .collections td {
    padding: 2px 6px;
    text-align: left;
    white-space: nowrap;
  }
  .collections .count {
    text-align: right;
    font-variant-numeric: tabular-nums;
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
