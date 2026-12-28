<script lang="ts">
  import type { Snippet } from "svelte";
  import {
    timeText,
    type AutomationChange,
    type AutomationStatus,
  } from "./automations";
  import {
    decisionText,
    dropOf,
    dropPlace,
    heldCount,
    heldText,
    holdOf,
    holdPlace,
    lineKey,
    lineStateText,
    moveOf,
    movePlace,
    resendOf,
    resendPlace,
    shortHub,
    waitingCount,
    type QueuedBatches,
  } from "./batch-queue";

  /**
   * DB へ送る前のバッチ（S10b B4-5）: DB Command の版ごとの件数と今の様子、保留の
   * 一覧。操作の確かめと送信は、窓のほかの操作と同じく親がする。
   */
  let {
    status,
    current,
    batches,
    issue,
    asking,
    changeButton,
    batchButton,
    confirm,
  }: {
    status: AutomationStatus;
    /** `status` が今の状態か。読み直せていなければ、様子と操作を出さない。 */
    current: boolean;
    /** まだ読めていないか、読み直せなければ null。 */
    batches: QueuedBatches | null;
    issue: string | null;
    asking: { change: AutomationChange; at: string } | null;
    changeButton: Snippet<[AutomationChange, string]>;
    batchButton: Snippet<[string, string, string]>;
    confirm: Snippet<[AutomationChange]>;
  } = $props();

  const queue = $derived(status.batches);
  const held = $derived(heldCount(queue));
  const shown = $derived(batches?.held ?? []);
</script>

<section data-automation-queue>
  <h3>DB へ送る前のバッチ</h3>
  <p data-automation-queue-count>
    待っているもの {waitingCount(queue)} 件、保留 {held} 件（合わせて {queue.limit}
    件まで控えます）
  </p>
  <div class="table-wrap">
    <table aria-label="DB Command ごとのバッチ">
      <thead>
        <tr>
          <th scope="col">DB Command（版）・Hub</th>
          <th scope="col">待ち</th>
          <th scope="col">保留</th>
          <th scope="col">先頭を控えた時刻</th>
          <th scope="col">様子</th>
          <th scope="col"><span class="visually-hidden">操作</span></th>
        </tr>
      </thead>
      <tbody>
        {#each queue.lines as line (lineKey(line))}
          {@const move = moveOf(status, line)}
          {@const hold = holdOf(line, batches)}
          <tr data-automation-line={line.contractVersion}>
            <td
              >{line.command}（{line.contractVersion}）<br /><span
                class="detail"
                title={line.hubId}>Hub {shortHub(line.hubId)}</span
              ></td
            >
            <td>{line.waiting}</td>
            <td>{line.held}</td>
            <td class="time"
              >{line.firstStoredAtMs === undefined
                ? ""
                : timeText(line.firstStoredAtMs)}</td
            >
            <td data-automation-line-state
              >{current
                ? lineStateText(status, line)
                : "今の様子は確かめられません"}</td
            >
            <td class="actions"
              >{#if current}
                {#if move}{@render changeButton(move, movePlace(line))}{/if}
                {#if hold}{@render changeButton(hold, holdPlace(line))}{/if}
              {/if}</td
            >
          </tr>
          {#if asking && [movePlace(line), holdPlace(line)].includes(asking.at)}
            <tr><td colspan="6">{@render confirm(asking.change)}</td></tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </div>

  {#if issue}
    <p class="notice" role="alert" data-automation-queue-issue>
      保留の一覧を読めません。{issue}
    </p>
  {:else if held}
    <h4>保留のバッチ</h4>
    {#if batches === null}
      <p role="status">読んでいます…</p>
    {:else}
      {#if held > shown.length}
        <p data-automation-held-more>
          古い順に {shown.length} 件を出しています（全部で {held} 件）。
        </p>
      {/if}
      <div class="table-wrap">
        <table aria-label="保留のバッチ">
          <thead>
            <tr>
              <th scope="col">合図の時刻</th>
              <th scope="col">名前</th>
              <th scope="col">記録の名前</th>
              <th scope="col">バッチの識別</th>
              <th scope="col">DB Command（版）・Hub</th>
              <th scope="col">理由</th>
              <th scope="col"><span class="visually-hidden">操作</span></th>
            </tr>
          </thead>
          <tbody>
            {#each shown as row (row.batch.runId)}
              {@const run = row.batch.runId}
              {@const resend = resendOf(row)}
              {@const decided = decisionText(row.batch)}
              <tr data-automation-held={run}>
                <td class="time">{timeText(row.triggeredAtMs)}</td>
                <td>{row.automationName}</td>
                <td>{row.batch.recordName}</td>
                <td>{row.batch.batchId}</td>
                <td
                  >{row.batch.command}（{row.batch.contractVersion}）<br /><span
                    class="detail"
                    title={row.hubId}>Hub {shortHub(row.hubId)}</span
                  ></td
                >
                <td
                  >{heldText(row)}{#if decided}<br /><span class="detail"
                      >最後の操作: {decided}</span
                    >{/if}</td
                >
                <td class="actions">
                  {@render batchButton(
                    run,
                    dropOf(row).name,
                    row.batch.sentAtMs === undefined
                      ? "バッチの内容"
                      : "調べ方",
                  )}
                  {#if current}
                    {#if resend}{@render changeButton(
                        resend,
                        resendPlace(run),
                      )}{/if}
                    {@render changeButton(dropOf(row), dropPlace(run))}
                  {/if}
                </td>
              </tr>
              {#if asking && [resendPlace(run), dropPlace(run)].includes(asking.at)}
                <tr><td colspan="7">{@render confirm(asking.change)}</td></tr>
              {/if}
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
  }
  h3,
  h4,
  p {
    margin: 0;
  }
  h3 {
    font-size: 0.95rem;
  }
  h4 {
    font-size: 0.85rem;
  }
  .detail {
    color: var(--banto-text-muted);
  }
  .notice {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-danger);
    background: var(--banto-surface);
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
  th,
  .time {
    white-space: nowrap;
  }
  .actions {
    text-align: right;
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
