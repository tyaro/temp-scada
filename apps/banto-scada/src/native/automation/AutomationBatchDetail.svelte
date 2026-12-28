<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import {
    automationErrorText,
    createReader,
    runOutcomeText,
    timeText,
    type AutomationHost,
    type AutomationSnapshot,
  } from "./automations";
  import { decisionText } from "./batch-queue";
  import {
    batchResultText,
    investigationSteps,
    otherHubText,
    sentValueText,
    type AutomationBatch,
  } from "./batch-record";

  /**
   * 1 回の実行のバッチ記録（S10b B4-3）: 送った内容と、結果不明のときの調べ方。
   * 実行ごとに親が作り直す。確かめることの一覧から処理が消えても、閉じるまで残す。
   */
  let {
    host,
    runId,
    name,
    snapshot,
    onclose,
  }: {
    host: AutomationHost;
    runId: string;
    name: string;
    /** 状態を読み直すたびに変わる。 */
    snapshot: AutomationSnapshot;
    onclose: () => void;
  } = $props();

  let shown = $state.raw<AutomationBatch | null | undefined>(undefined);
  let issue = $state<string | null>(null);
  let heading = $state<HTMLElement>();
  const reader = createReader<AutomationBatch | null>(
    () => host.batch(runId),
    (answer) => {
      if ("value" in answer) shown = answer.value;
      issue =
        "error" in answer ? automationErrorText("read", answer.error) : null;
    },
  );
  // 片付くまで、内容が変わる（保留も、管理者の操作で動く）。
  $effect(() => {
    void snapshot;
    untrack(() => {
      const settled =
        shown === null ||
        (shown && !["waiting", "held"].includes(shown.batch.state));
      if ((!settled || issue) && !reader.waiting()) reader.ask();
    });
  });
  onMount(() => heading?.focus());
  onDestroy(() => reader.cancel());

  const steps = $derived(shown ? investigationSteps(shown) : []);
  const otherHub = $derived(
    shown
      ? otherHubText(
          shown,
          snapshot.kind === "loaded" && !snapshot.stale
            ? snapshot.status.hubId
            : undefined,
        )
      : null,
  );
</script>

<section aria-label="バッチの記録の内容" data-automation-batch={runId}>
  <div class="head">
    <h3 tabindex="-1" bind:this={heading}>バッチの記録の内容: {name}</h3>
    <button
      type="button"
      onclick={onclose}
      aria-label="バッチの記録の内容を閉じる">閉じる</button
    >
  </div>
  {#if issue}
    <p class="notice" role="alert" data-automation-batch-issue>
      控えた内容を読めません。{issue}
    </p>
  {/if}
  {#if shown === undefined}
    {#if !issue}<p role="status">読んでいます…</p>{/if}
  {:else if shown === null}
    <p>
      この実行の控えはありません。DB
      へ送る値を控える前に終わったか、古い記録として消えています。
    </p>
  {:else}
    {@const { run, batch, sourceId, hubId } = shown}
    <p data-automation-batch-result>
      <strong>{runOutcomeText(run)}</strong><br />{batchResultText(shown)}
    </p>
    {#if otherHub}
      <p class="notice" data-automation-batch-other-hub>{otherHub}</p>
    {/if}
    {#if steps.length}
      <div class="steps">
        <h4>調べ方（Hub と DB の管理者）</h4>
        <ol data-automation-batch-steps>
          {#each steps as step, index (index)}<li>{step}</li>{/each}
        </ol>
      </div>
    {/if}
    <dl>
      <dt>Hub ID</dt>
      <dd class="copy" data-automation-batch-hub>{hubId ?? "不明"}</dd>
      <dt>送信元 ID</dt>
      <dd class="copy" data-automation-batch-source>{sourceId}</dd>
      <dt>相関 ID</dt>
      <dd class="copy" data-automation-batch-correlation>
        {batch.correlationId ?? "まだ送っていません"}
      </dd>
      <dt>記録の名前</dt>
      <dd class="copy">{batch.recordName}</dd>
      <dt>バッチの識別</dt>
      <dd class="copy">{batch.batchId}</dd>
      <dt>合図の時刻</dt>
      <dd>{timeText(run.triggeredAtMs)}</dd>
      <dt>送信直前の印の時刻</dt>
      <dd>
        {batch.sentAtMs === undefined ? "ありません" : timeText(batch.sentAtMs)}
      </dd>
      {#if decisionText(batch)}
        <dt>最後の操作</dt>
        <dd data-automation-batch-decision>{decisionText(batch)}</dd>
      {/if}
      <dt>DB Command</dt>
      <dd>{batch.command}（版 {batch.contractVersion}）</dd>
    </dl>
    {#if batch.values}
      <div class="table-wrap">
        <table aria-label="控えた値">
          <thead><tr><th scope="col">列</th><th scope="col">値</th></tr></thead>
          <tbody>
            {#each batch.values as value (value.column)}
              <tr
                ><th scope="row">{value.column}</th><td
                  >{sentValueText(value.value)}</td
                ></tr
              >
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

<style>
  section {
    display: grid;
    gap: 0.5rem;
    min-width: 0;
    padding: 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1rem;
  }
  h3,
  h4,
  p,
  ol,
  dl,
  dd {
    margin: 0;
  }
  h3 {
    font-size: 0.95rem;
    overflow-wrap: anywhere;
  }
  h4 {
    font-size: 0.85rem;
  }
  .notice {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-danger);
  }
  .steps,
  ol {
    display: grid;
    gap: 0.3rem;
  }
  ol {
    padding-left: 1.4rem;
  }
  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 0.2rem 0.8rem;
  }
  dt {
    color: var(--banto-text-muted);
  }
  dd {
    overflow-wrap: anywhere;
  }
  .copy {
    user-select: all;
  }
  button {
    flex: none;
    padding: 0.2rem 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
    white-space: nowrap;
  }
  .table-wrap {
    max-height: 30vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.2rem 0.4rem;
    text-align: left;
    font-weight: normal;
    overflow-wrap: anywhere;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
    font-weight: 600;
  }
</style>
