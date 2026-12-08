<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import {
    confirmationBinding,
    confirmationStale,
    HUB_ARRIVED_TEXT,
    reasonText,
  } from "../operation";
  import type { Project } from "../project";
  import type { OperationHost } from "../operation-faceplate";
  import {
    BatchNotSentError,
    batchTable,
    buildBatchPlan,
    MAX_BATCH_ROWS,
    type BatchPlanRow,
    type OperationWriteBatchRequest,
  } from "../operation-batch";
  import {
    allTableRows,
    applyBatchProgress,
    applyBatchResult,
    batchProgressText,
    batchRowText,
    batchRowTone,
    batchSummaryText,
    batchValueText,
    markBatchUnsent,
    plannedRows,
    type BatchRowView,
    type TablePlacement,
  } from "../table-batch-run";
  import {
    batchPlanWithTags,
    pressTagBlock,
    type TagoutDisplay,
  } from "../tagout-marks";

  /**
   * 選んで一括の確認の小窓（screen-write-entry §6、#312 W4d）。見出しに操作名の
   * 全文を出し（タッチで `<title>` を見られない、#474 オーナー）、対象の一覧
   * （機器番号と名称・書く値）を確かめて「実行」。実行中は閉じられず、
   * 「残りを取消」は次の行を送らないだけ。行ごとの結果の正は host の答え。
   */
  let {
    project,
    host,
    tagout,
    placement,
    actionIndex,
    selected,
    onselect,
    onclose,
    focusFallback,
  }: {
    project: Project;
    host: OperationHost;
    /**
     * 札の写し（#315 T4b）。札の機器の行（札を確かめられない行を含む）は
     * 「書けない」と理由を出して要求から外す。無ければ札で外さない。
     */
    tagout?: TagoutDisplay;
    placement: TablePlacement;
    actionIndex: number;
    /** 表で選んだ行（確認の段で全選択・全解除すると替わる）。 */
    selected: readonly number[];
    /** 全選択・全解除（表の選択も替える）。 */
    onselect: (rows: number[]) => void;
    onclose: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  type Phase = "confirm" | "running" | "done";
  let phase = $state<Phase>("confirm");
  let running = $state.raw<{
    request: OperationWriteBatchRequest;
    plan: readonly BatchPlanRow[];
  }>();
  let rows = $state.raw<BatchRowView[]>([]);
  let summary = $state<string | null>(null);
  let cancelRequested = $state(false);
  /** 取消を受け付けなかった（もう終わった・別の一括）。 */
  let cancelRefused = $state(false);

  const shape = $derived(
    batchTable(project, placement.screenId, placement.objectId),
  );
  const tagged = $derived(
    batchPlanWithTags(
      buildBatchPlan(project, {
        projectId: host.projectId,
        projectDigest: host.projectDigest,
        screenId: placement.screenId,
        objectId: placement.objectId,
        actionIndex,
        selected,
      }),
      (equipmentId) => pressTagBlock(tagout, equipmentId),
    ),
  );
  const plan = $derived(tagged.plan);
  /** 実行した一覧の札の理由（実行の後は実行したときの文のまま）。 */
  let runTagTexts = $state.raw<ReadonlyMap<number, string>>(new Map());
  const tagTexts = $derived(
    phase === "confirm" ? tagged.tagTexts : runTagTexts,
  );
  const action = $derived(shape?.actions?.[actionIndex]);
  const title = $derived(`一括: ${action?.label ?? "（ボタンがありません）"}`);
  // 確認の段は今の選択から、実行の後は実行した一覧で出す。
  const views = $derived(
    phase === "confirm" ? (plan.ok ? plannedRows(plan.rows) : []) : rows,
  );
  const blockedOf = $derived(
    new Map(
      (phase === "confirm" ? (plan.ok ? plan.rows : []) : (running?.plan ?? []))
        .filter((row) => row.blocked)
        .map((row) => [row.row, row.blocked as string]),
    ),
  );
  const planMessage = $derived(
    plan.ok
      ? plan.request
        ? null
        : "選んだ行はどれも書けません"
      : plan.reason === "no_rows"
        ? "表のチェックで行を選んでください"
        : plan.reason === "too_many_rows"
          ? `1 回に送れるのは ${MAX_BATCH_ROWS} 行までです`
          : "この表の一括は使えません",
  );
  /**
   * 確認を開いたときの読取りの Hub（§7.1 の 7）。全行に同じ組を載せる。保留
   * （null）なら実行できない。確認の間に変われば小窓を閉じて送らない。
   */
  let seen = $state(untrack(() => confirmationBinding(host)));
  /** 保留で開いた確認に、後から届いた読取りの組。操作員が確かめるまで結び付けない。 */
  const arrived = $derived(
    phase === "confirm" && seen === null ? confirmationBinding(host) : null,
  );
  function bindArrived() {
    const now = confirmationBinding(host);
    if (phase === "confirm" && seen === null && now) seen = now;
  }
  $effect(() => {
    if (phase === "confirm" && seen !== null && confirmationStale(host, seen))
      untrack(() => onclose());
  });
  const hubPending = $derived(
    seen === null && !arrived ? reasonText("hub_pending") : null,
  );
  const canExecute = $derived(
    phase === "confirm" &&
      plan.ok &&
      plan.request !== null &&
      !!host.batch &&
      seen !== null,
  );

  async function execute() {
    if (!canExecute || !plan.ok || !plan.request || !host.batch) return;
    if (seen === null || confirmationStale(host, seen)) {
      onclose();
      return;
    }
    const request = seen ? { ...plan.request, hub: seen } : plan.request;
    running = { request, plan: plan.rows };
    runTagTexts = tagged.tagTexts;
    rows = plannedRows(plan.rows);
    summary = null;
    cancelRequested = false;
    cancelRefused = false;
    phase = "running";
    try {
      const result = await host.batch.run(request, (progress) => {
        if (running?.request === request)
          rows = applyBatchProgress(rows, request, progress);
      });
      rows = applyBatchResult(rows, request, result);
      summary = batchSummaryText(rows, result);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (error instanceof BatchNotSentError) {
        // IPC を呼ぶ前に止めた: どの行も送っていない（#476 オーナー）。
        rows = markBatchUnsent(rows, request);
        summary = `送っていません: 進み具合を受け取る準備ができませんでした（${message}）`;
      } else {
        // IPC を呼んだ後: 送ったかもしれないので結果不明（再送しない）。
        rows = applyBatchResult(rows, request, {
          reason: null,
          stoppedAt: null,
          rows: [],
        });
        summary = `一括の答えを受け取れませんでした。現在値を確かめてください（${message}）`;
      }
    }
    phase = "done";
  }
  // 取消は答えを見る（#476 オーナー）。受け付けなかったら押せる状態へ戻す。
  async function cancelRest() {
    if (phase !== "running" || !host.batch || cancelRequested) return;
    cancelRequested = true;
    cancelRefused = false;
    let accepted = false;
    try {
      accepted = await host.batch.cancel();
    } catch {
      accepted = false;
    }
    if (!accepted) {
      cancelRequested = false;
      cancelRefused = phase === "running";
    }
  }
  function executeKey(event: KeyboardEvent) {
    if (event.key !== "Enter" && event.key !== " ") return;
    // 押しっぱなしで送らない（§5.5）。Space は押し間違いを避けて送らない。
    event.preventDefault();
    if (event.key === "Enter" && !event.repeat) void execute();
  }
</script>

<Modal
  open
  {title}
  width="520px"
  closeOnOverlayClick={phase !== "running"}
  onRequestClose={() => phase !== "running"}
  {onclose}
  {focusFallback}
>
  <div
    class="table-batch"
    data-table-batch-dialog={actionIndex}
    data-table-batch-phase={phase}
  >
    {#if host.simulated}<p class="note" data-operation-simulated>
        模擬: Hub へは送らず、模擬値を変えます
      </p>{/if}
    {#if phase === "confirm"}
      <div class="select-all">
        <button
          type="button"
          data-table-batch-select-all
          disabled={!shape}
          onclick={() => shape && onselect(allTableRows(shape))}>全選択</button
        ><button
          type="button"
          data-table-batch-select-none
          disabled={selected.length === 0}
          onclick={() => onselect([])}>全解除</button
        >
      </div>
      {#if planMessage}<p class="note" role="status" data-table-batch-message>
          {planMessage}
        </p>{/if}
      {#if hubPending}<p class="note" role="status" data-table-batch-hub>
          {hubPending}
        </p>{/if}
      {#if arrived}<p class="note" role="status" data-table-batch-arrived>
          {HUB_ARRIVED_TEXT}
          <button type="button" data-table-batch-bind onclick={bindArrived}
            >確かめる</button
          >
        </p>{/if}
    {:else if running}
      <p class="progress" role="status" data-table-batch-progress>
        {phase === "running"
          ? batchProgressText(rows, running.request)
          : `${running.request.rows.length} 行の一括を終えました`}{phase ===
          "running" && cancelRequested
          ? "（残りを取り消しています）"
          : ""}{phase === "running" && cancelRefused
          ? "（取消を受け付けませんでした）"
          : ""}
      </p>
    {/if}
    {#if views.length}
      <table class="rows">
        <thead><tr><th>機器</th><th>書く値</th><th>状態</th></tr></thead>
        <tbody>
          {#each views as view (view.row)}
            <tr
              data-table-batch-row={view.row}
              data-table-batch-state={view.state.kind}
              data-table-batch-outcome={view.state.kind === "done"
                ? view.state.result.outcome
                : undefined}
              class={batchRowTone(view)}
            >
              <td
                ><strong>{view.code || "（機器なし）"}</strong>
                {view.name}</td
              >
              <td>{batchValueText(view)}</td>
              <td data-table-batch-row-text
                >{batchRowText(
                  view,
                  blockedOf.get(view.row),
                  tagTexts.get(view.row),
                )}</td
              >
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if phase === "running"}<p class="note">
        送信中に閉じることはできません。取消は次の行から送らないだけで、送った行は取り消しません。
      </p>{/if}
    {#if summary}<p class="summary" role="status" data-table-batch-summary>
        {summary}
      </p>{/if}
    <div class="actions">
      {#if phase === "running"}
        <button
          type="button"
          data-table-batch-cancel
          disabled={cancelRequested}
          onclick={() => void cancelRest()}>残りを取消</button
        >
      {:else}
        <button type="button" data-table-batch-close onclick={onclose}
          >{phase === "done" ? "閉じる" : "取消"}</button
        >
      {/if}
      {#if phase === "confirm"}
        <button
          type="button"
          class="execute"
          data-table-batch-execute
          disabled={!canExecute}
          onkeydown={executeKey}
          onkeyup={(event) => {
            if (event.key === " ") event.preventDefault();
          }}
          onclick={() => void execute()}>実行</button
        >
      {/if}
    </div>
  </div>
</Modal>

<style>
  .table-batch {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  p {
    margin: 0;
  }
  .note {
    color: var(--banto-text-muted);
  }
  .select-all,
  .actions {
    display: flex;
    gap: 6px;
  }
  .actions {
    justify-content: flex-end;
  }
  .rows {
    width: 100%;
    border-collapse: collapse;
  }
  .rows th,
  .rows td {
    padding: 4px 6px;
    border-bottom: 1px solid var(--banto-border);
    text-align: left;
    vertical-align: top;
  }
  .rows th {
    color: var(--banto-text-muted);
    font-weight: normal;
  }
  .rows tr.warn td:last-child {
    color: var(--banto-text-muted);
  }
  .rows tr.danger td:last-child,
  .summary {
    color: var(--banto-danger);
  }
</style>
