<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import AutomationBatchDetail from "./AutomationBatchDetail.svelte";
  import AutomationBatchQueue from "./AutomationBatchQueue.svelte";
  import AutomationDatasets from "./AutomationDatasets.svelte";
  import { DatasetExporter } from "./dataset-export.svelte";
  import { needsCurrentState, type QueuedBatches } from "./batch-queue";
  import {
    AUTOMATION_RUNS_SHOWN,
    automationErrorText,
    automationIssues,
    automationRows,
    changeKey,
    changeText,
    createReader,
    executionText,
    issueLabel,
    orphanExecutions,
    rowPlace,
    runChange,
    runOutcomeText,
    runTriggerText,
    stillAsked,
    timeText,
    type AutomationChange,
    type AutomationHost,
    type AutomationSnapshot,
    type RunRecord,
  } from "./automations";

  /**
   * 自動の処理の窓（server-automation 設計 §5 の A3-2）: 確かめること、適用中の
   * 処理、実行記録。止める・再開・後始末のやり直しは、確かめてから送る。
   */
  let {
    open,
    host,
    snapshot,
    allowed,
    refresh,
    onclose,
    focusFallback,
  }: {
    open: boolean;
    host: AutomationHost;
    snapshot: AutomationSnapshot;
    allowed: boolean;
    refresh: () => void;
    onclose: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  const status = $derived(snapshot.kind === "loaded" ? snapshot.status : null);
  const unknown = $derived(
    snapshot.kind === "failed"
      ? snapshot.reason
      : snapshot.kind === "loaded"
        ? snapshot.stale
        : null,
  );
  const issues = $derived(status ? automationIssues(status) : []);
  const rows = $derived(status ? automationRows(status) : []);
  const orphans = $derived(status ? orphanExecutions(status) : []);

  let runs = $state.raw<RunRecord[] | null>(null);
  let runsIssue = $state<string | null>(null);
  const runsReader = createReader<RunRecord[]>(
    () => host.runs(AUTOMATION_RUNS_SHOWN),
    (answer) => {
      if ("value" in answer) runs = answer.value;
      runsIssue =
        "error" in answer ? automationErrorText("read", answer.error) : null;
    },
  );
  // 開いている間、状態を読み直すたびに記録も読む。
  $effect(() => {
    void snapshot;
    if (!open) runsReader.cancel();
    else if (!runsReader.waiting()) untrack(() => runsReader.ask());
  });
  onDestroy(() => runsReader.cancel());

  /** 1 件ずつ決めるバッチ。読み直せなければ、前のものは出さない。 */
  let batches = $state.raw<QueuedBatches | null>(null);
  let batchesIssue = $state<string | null>(null);
  const batchesReader = createReader<QueuedBatches>(
    () => host.batches(),
    (answer) => {
      batches = "value" in answer ? answer.value : null;
      batchesIssue =
        "error" in answer ? automationErrorText("read", answer.error) : null;
    },
  );
  const queued = $derived((status?.batches.lines.length ?? 0) > 0);
  $effect(() => {
    void snapshot;
    if (!open || !queued) batchesReader.cancel();
    else if (!batchesReader.waiting()) untrack(() => batchesReader.ask());
  });
  onDestroy(() => batchesReader.cancel());

  /** 開いているバッチ記録の控えと、開いた釦。 */
  let batch = $state.raw<{
    runId: string;
    name: string;
    from: HTMLElement;
  } | null>(null);
  async function closeBatch() {
    const from = batch?.from;
    batch = null;
    await tick();
    if (from?.isConnected) from.focus();
  }

  // 窓を閉じても続くので、ここで持つ。
  const exporter = new DatasetExporter(() => host.datasets);

  /** 確かめている操作。押した釦の場所（`at`）にだけ出す。 */
  let asking = $state.raw<{ change: AutomationChange; at: string } | null>(
    null,
  );
  let busy = $state(false);
  let message = $state.raw<{ text: string; failed: boolean } | null>(null);
  let messageBox = $state<HTMLElement>();
  /** 閉じる前に始めた操作の答えを、開き直した画面に出さない。 */
  let shown = 0;
  $effect(() => {
    if (open) return;
    untrack(() => {
      shown += 1;
      asking = null;
      message = null;
      batch = null;
    });
  });

  // 確かめている間に版・停止の記録・実行が変わったら、古い確かめを閉じる
  // （server も送られた内容を照合する）。
  $effect(() => {
    if (!status || busy || !asking) return;
    if (!offered(asking.change)) {
      untrack(() =>
        say({
          text: "処理の状態を確かめられなくなったため、確かめを閉じました。操作はしていません。",
          failed: true,
        }),
      );
      return;
    }
    if (stillAsked(status, asking.at, asking.change, batches)) return;
    untrack(() =>
      say({
        text: "確かめている間に処理の状態が変わったため、確かめを閉じました。今の状態を見てから、もう一度操作してください。",
        failed: true,
      }),
    );
  });

  /** 状態を読めていない間は、バッチの操作をさせない。 */
  const offered = (change: AutomationChange) =>
    unknown === null || !needsCurrentState(change);

  /** 確かめを閉じて、結果の文を出す。 */
  async function say(next: { text: string; failed: boolean }) {
    asking = null;
    message = next;
    // 押した釦は無くなるので、結果の文へ移す。
    await tick();
    messageBox?.focus();
  }

  /** 「送るのをやめる」の隣に「やめる」を置くと、取り違える。 */
  const asksToGiveUp = (change: AutomationChange) =>
    change.kind === "batchDrop";
  function ask(change: AutomationChange, at: string) {
    asking = { change, at };
    message = null;
  }
  async function send(change: AutomationChange) {
    if (busy || !offered(change)) return;
    busy = true;
    const mine = shown;
    let next: { text: string; failed: boolean };
    try {
      next = { text: await runChange(host, change), failed: false };
    } catch (error) {
      next = { text: automationErrorText("change", error), failed: true };
    } finally {
      busy = false;
    }
    refresh();
    if (mine === shown) await say(next);
  }
</script>

{#snippet changeButton(change: AutomationChange, at: string)}
  {#if asking?.at !== at && offered(change)}
    <button
      type="button"
      disabled={!allowed || busy}
      onclick={() => ask(change, at)}
      aria-label={`${change.name}: ${changeText(change).open}`}
      data-automation-change={changeKey(change)}
      >{changeText(change).open}</button
    >
  {/if}
{/snippet}

{#snippet batchButton(runId: string, name: string, label: string)}
  <button
    type="button"
    onclick={(event) => (batch = { runId, name, from: event.currentTarget })}
    aria-label={`${name}: ${label}`}
    data-automation-batch-open={runId}>{label}</button
  >
{/snippet}

{#snippet confirm(change: AutomationChange)}
  <div class="confirm" data-automation-confirm>
    <p>{changeText(change).confirm}</p>
    <div class="actions">
      <button
        type="button"
        class="primary"
        disabled={!allowed || busy}
        onclick={() => void send(change)}
        data-automation-yes>{changeText(change).yes}</button
      >
      <button type="button" disabled={busy} onclick={() => (asking = null)}
        >{asksToGiveUp(change) ? "決めずに戻る" : "やめる"}</button
      >
    </div>
  </div>
{/snippet}

<Modal {open} title="自動の処理" width="1000px" {onclose} {focusFallback}>
  <div class="automations" data-automation-window>
    {#if unknown !== null}
      <p class="notice" role="alert" data-automation-unknown>
        処理の状態を確かめられません。{unknown}{#if status}表示は前に読めたときのもので、今の状態とは限りません。{/if}
      </p>
    {/if}
    {#if !allowed}
      <p class="detail" data-automation-admin>
        止める・再開・後始末のやり直しと、バッチの操作ができるのは管理者だけです。操作するには、管理者でログインしてください。
      </p>
    {/if}
    {#if message}
      <p
        class:notice={message.failed}
        role={message.failed ? "alert" : "status"}
        tabindex="-1"
        bind:this={messageBox}
        data-automation-message
      >
        {message.text}
      </p>
    {/if}

    {#if status}
      <section>
        <h3>確かめること</h3>
        {#if issues.length}
          <ul class="issues">
            {#each issues as issue (issue.key)}
              {@const action = issue.action}
              <li data-automation-issue={issue.kind}>
                <div class="issue">
                  <div>
                    <strong
                      >{issueLabel(issue.kind)}{issue.name
                        ? `: ${issue.name}`
                        : ""}</strong
                    >
                    <p>{issue.text}</p>
                    {#if issue.atMs !== undefined}<span class="time"
                        >{timeText(issue.atMs)}</span
                      >{/if}
                  </div>
                  {#if action}{@render changeButton(action, issue.key)}{/if}
                  {#if issue.batch}
                    {@render batchButton(
                      issue.batch.runId,
                      issue.name,
                      issue.batch.sent ? "調べ方" : "バッチの内容",
                    )}
                  {/if}
                </div>
                {#if asking?.at === issue.key}
                  {@render confirm(asking.change)}
                {/if}
              </li>
            {/each}
          </ul>
        {:else if unknown === null}
          <p data-automation-no-issue>ありません。</p>
        {/if}
      </section>

      {#if batch}
        {#key batch.runId}
          <AutomationBatchDetail
            {host}
            runId={batch.runId}
            name={batch.name}
            {snapshot}
            onclose={() => void closeBatch()}
          />
        {/key}
      {/if}

      {#if queued}
        <AutomationBatchQueue
          {status}
          current={unknown === null}
          {batches}
          issue={batchesIssue}
          {asking}
          {changeButton}
          {batchButton}
          {confirm}
        />
      {/if}

      <section>
        <h3>適用中の処理</h3>
        {#if status.applied}
          <p class="detail" data-automation-applied>
            {timeText(status.applied.appliedAtMs)} に「{status.applied
              .appliedBy}」が適用（{status.applied.revision} 回目の適用）
          </p>
        {/if}
        <div class="table-wrap">
          <table aria-label="適用中の処理">
            <thead>
              <tr>
                <th scope="col">名前</th>
                <th scope="col">合図</th>
                <th scope="col">状態</th>
                <th scope="col"><span class="visually-hidden">操作</span></th>
              </tr>
            </thead>
            <tbody>
              {#each rows as row (row.id)}
                {@const at = rowPlace(row.id)}
                <tr data-automation-row={row.id}>
                  <td>{row.name}</td>
                  <td>{row.trigger}</td>
                  <td data-automation-state>{row.state}</td>
                  <td>{@render changeButton(row.change, at)}</td>
                </tr>
                {#if asking?.at === at}
                  <tr><td colspan="4">{@render confirm(asking.change)}</td></tr>
                {/if}
              {/each}
              {#each orphans as row (row.runId)}
                <tr data-automation-orphan={row.runId}>
                  <td>{row.automationName}（前の定義）</td>
                  <td>{row.tags.request} の立ち上がり</td>
                  <td>{executionText(row)}</td>
                  <td></td>
                </tr>
              {/each}
              {#if !rows.length && !orphans.length}
                <tr><td colspan="4">適用した処理はありません。</td></tr>
              {/if}
            </tbody>
          </table>
        </div>
      </section>

      <section>
        <h3>実行記録（新しい {AUTOMATION_RUNS_SHOWN} 件まで）</h3>
        {#if runsIssue}
          <p class="notice" role="alert" data-automation-runs-issue>
            実行記録を読めません。{runsIssue}
          </p>
        {/if}
        {#if runs === null}
          {#if !runsIssue}<p role="status">読んでいます…</p>{/if}
        {:else}
          <div class="table-wrap">
            <table aria-label="実行記録">
              <thead>
                <tr>
                  <th scope="col">合図の時刻</th>
                  <th scope="col">名前</th>
                  <th scope="col">合図の値</th>
                  <th scope="col">結果</th>
                  <th scope="col">書いた件数</th>
                  <th scope="col">終えた時刻</th>
                  <th scope="col"
                    ><span class="visually-hidden">バッチの記録</span></th
                  >
                </tr>
              </thead>
              <tbody>
                {#each runs as run (run.id)}
                  <tr
                    class:bad={run.outcome === "failed" ||
                      run.outcome === "uncertain"}
                    data-automation-run={run.id}
                  >
                    <td>{timeText(run.triggeredAtMs)}</td>
                    <td>{run.automationName}</td>
                    <td>{runTriggerText(run)}</td>
                    <td data-automation-run-outcome>{runOutcomeText(run)}</td>
                    <td>{run.writes}</td>
                    <td
                      >{run.finishedAtMs === undefined
                        ? ""
                        : timeText(run.finishedAtMs)}</td
                    >
                    <td
                      >{#if run.batchSent !== undefined}{@render batchButton(
                          run.id,
                          run.automationName,
                          "バッチの内容",
                        )}{/if}</td
                    >
                  </tr>
                {:else}
                  <tr><td colspan="7">まだありません。</td></tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </section>

      <AutomationDatasets
        host={host.datasets}
        hubId={status.hubId}
        databaseKey={status.databaseKey}
        {allowed}
        {exporter}
      />
    {/if}
  </div>
</Modal>

<style>
  .automations {
    display: grid;
    gap: 1rem;
    color: var(--banto-text);
    font-size: 0.85rem;
  }
  section {
    display: grid;
    gap: 0.5rem;
    min-width: 0;
  }
  h3,
  p,
  ul {
    margin: 0;
  }
  h3 {
    font-size: 0.95rem;
  }
  .detail {
    color: var(--banto-text-muted);
  }
  .notice {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-danger);
    background: var(--banto-surface);
  }
  .issues {
    display: grid;
    gap: 0.5rem;
    padding: 0;
    list-style: none;
  }
  .issues li {
    padding: 0.5rem 0.6rem;
    border-radius: 4px;
    background: var(--banto-warning-tint);
    color: var(--banto-warning-tint-text);
  }
  .issue {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 1rem;
  }
  .issue button {
    flex: none;
  }
  .confirm {
    display: grid;
    gap: 0.5rem;
    margin-top: 0.4rem;
    padding: 0.5rem 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
  button {
    padding: 0.2rem 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
    white-space: nowrap;
  }
  button.primary {
    border-color: currentColor;
    font-weight: 600;
  }
  button:disabled {
    opacity: 0.55;
  }
  .table-wrap {
    max-height: 40vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.4rem;
    text-align: left;
    vertical-align: top;
    overflow-wrap: anywhere;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
  tr.bad [data-automation-run-outcome] {
    font-weight: 600;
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
