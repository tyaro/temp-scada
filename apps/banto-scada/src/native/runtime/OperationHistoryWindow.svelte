<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import type { Project } from "../../lib/project";
  import { ipcErrorText } from "../../lib/operation-faceplate";
  import {
    HISTORY_OUTCOMES,
    operationHistoryLine,
    operationHistoryQuery,
    type HistoryOutcome,
    type OperationHistoryHost,
    type OperationHistoryRow,
  } from "../../lib/operation-history";
  import {
    filterTagEvents,
    historyRequest,
    mergeHistory,
    historyEmptyText,
    TAG_HISTORY_LIMIT,
    TAG_HISTORY_TRUNCATED_TEXT,
    tagHistoryIssueText,
    tagHistoryLine,
    tagHistoryTruncated,
    type HistoryFilter,
    type TagEvent,
    type TagHistoryHost,
  } from "../../lib/tag-history";

  /**
   * 操作履歴の窓（段階3の運転操作 設計 §9 の照会、O4b）。読むだけ。行は host が
   * 適用中の Project の実行記録から新しい順に返す。開くたびに今の絞り込みで
   * 読み直し、「さらに読む」は最後に照会した条件の続きを読む。
   *
   * 区分「札」（#315 T4c）: server の札の履歴を照会のたびに上限まで読み、
   * 適用中の Project・期間・機器で絞って操作の行と時刻の順に並べる。札の履歴を
   * 読めなくても操作の行は出す。「さらに読む」は操作の行だけを読み足す。
   */
  let {
    open,
    host,
    tagHost,
    project,
    onclose,
    focusFallback,
  }: {
    open: boolean;
    host: OperationHistoryHost;
    tagHost: TagHistoryHost;
    project: Project;
    onclose: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  let from = $state(""),
    to = $state(""),
    equipmentId = $state("");
  let outcomes = $state<HistoryOutcome[]>(
    HISTORY_OUTCOMES.map(([outcome]) => outcome),
  );
  let tags = $state(true);
  /** 操作の行。操作の区分を選ばずに照会したときは null。 */
  let rows = $state.raw<OperationHistoryRow[] | null>([]);
  let tagEvents = $state.raw<TagEvent[]>([]);
  let tagIssue = $state<string | null>(null);
  let tagTruncated = $state(false);
  let nextBeforeSeq = $state<number | null>(null);
  let loaded = $state(false);
  /** 照会で操作の行を読めなかった（「該当なし」と断定しない、#495 オーナー）。 */
  let operationFailed = $state(false);
  let busy = $state(false);
  let issue = $state<string | null>(null);
  /** 表示中の行を取った条件。「さらに読む」はこれを使う。 */
  let submitted: HistoryFilter | null = null;
  /** 照会の番号。古い照会の応答は採らない（閉じる・照会し直す）。 */
  let generation = 0;

  const equipment = $derived(project.equipment ?? []);
  const emptyText = $derived(
    historyEmptyText({
      operationFailed,
      tagFailed: tagIssue !== null,
      tagTruncated,
    }),
  );
  const entries = $derived(
    mergeHistory(
      rows?.map((row) => ({
        atMs: row.requestedAtMs,
        line: operationHistoryLine(row, project),
      })) ?? null,
      nextBeforeSeq !== null,
      tagEvents.map((event) => ({
        atMs: event.atMs,
        line: tagHistoryLine(event, project),
      })),
    ),
  );

  // 開くたびに今の絞り込みで読み直す（記録は窓の外の書込みで増える）。
  $effect(() => {
    if (!open) {
      generation += 1;
      busy = false;
      return;
    }
    untrack(() => void load(false));
  });

  async function load(more: boolean) {
    const filter: HistoryFilter =
      more && submitted ? submitted : { from, to, equipmentId, outcomes, tags };
    const built = historyRequest(
      filter,
      project.manifest.projectId,
      more ? nextBeforeSeq : null,
    );
    if ("issue" in built) {
      issue = built.issue;
      return;
    }
    const mine = ++generation;
    busy = true;
    issue = null;
    const operation = built.operation;
    const tagFilter = more ? null : built.tags;
    const [opAnswer, tagAnswer] = await Promise.allSettled([
      operation ? host.history(operation) : Promise.resolve(null),
      tagFilter ? tagHost.history(TAG_HISTORY_LIMIT) : Promise.resolve(null),
    ]);
    if (mine !== generation) return;
    busy = false;
    if (opAnswer.status === "rejected") {
      issue = `操作履歴を読めません: ${ipcErrorText(opAnswer.reason)}`;
      if (more) return;
      operationFailed = true;
      rows = [];
      nextBeforeSeq = null;
    } else if (opAnswer.value === null) {
      if (!more) operationFailed = false;
      rows = null;
      nextBeforeSeq = null;
    } else {
      if (!more) operationFailed = false;
      rows =
        more && rows ? [...rows, ...opAnswer.value.rows] : opAnswer.value.rows;
      nextBeforeSeq = opAnswer.value.nextBeforeSeq;
    }
    submitted = { ...filter, outcomes: [...filter.outcomes] };
    loaded = true;
    if (more) return;
    tagIssue = null;
    tagTruncated = false;
    if (tagAnswer.status === "rejected") {
      tagEvents = [];
      tagIssue = tagHistoryIssueText(tagAnswer.reason);
    } else if (tagAnswer.value === null || !tagFilter) {
      tagEvents = [];
    } else {
      tagEvents = filterTagEvents(tagAnswer.value, tagFilter);
      tagTruncated = tagHistoryTruncated(tagAnswer.value);
    }
  }

  function toggle(outcome: HistoryOutcome, checked: boolean) {
    outcomes = checked
      ? [...outcomes, outcome]
      : outcomes.filter((item) => item !== outcome);
  }
</script>

<Modal {open} title="操作履歴" width="1200px" {onclose} {focusFallback}>
  <div class="operation-history" data-operation-history>
    <form
      class="toolbar"
      onsubmit={(event) => {
        event.preventDefault();
        void load(false);
      }}
    >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">開始（ローカル時刻）</span><input
          class="banto-field-control"
          type="datetime-local"
          step="1"
          bind:value={from}
          data-operation-history-from
        /></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">終了（ローカル時刻）</span><input
          class="banto-field-control"
          type="datetime-local"
          step="1"
          bind:value={to}
          data-operation-history-to
        /></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">機器</span><select
          class="banto-field-control"
          bind:value={equipmentId}
          data-operation-history-equipment
          ><option value="">すべて</option
          >{#each equipment as item (item.id)}<option value={item.id}
              >{item.code} {item.name}</option
            >{/each}</select
        ></label
      >
      <fieldset class="outcomes">
        <legend>区分</legend>
        {#each HISTORY_OUTCOMES as [outcome, text] (outcome)}
          <label
            ><input
              type="checkbox"
              checked={outcomes.includes(outcome)}
              onchange={(event) => toggle(outcome, event.currentTarget.checked)}
              data-operation-history-outcome={outcome}
            />{text}</label
          >
        {/each}
        <label class="tag-outcome"
          ><input
            type="checkbox"
            bind:checked={tags}
            data-operation-history-tags
          />札</label
        >
      </fieldset>
      <button type="submit" disabled={busy}>照会</button>
    </form>
    {#if issue}<p class="notice" role="alert">{issue}</p>{/if}
    {#if tagIssue}<p
        class="notice"
        role="alert"
        data-operation-history-tag-issue
      >
        {tagIssue}
      </p>{/if}
    <div class="table-wrap">
      <table aria-label="操作履歴">
        <thead>
          <tr>
            <th scope="col">受付時刻</th>
            <th scope="col">利用者</th>
            <th scope="col">端末</th>
            <th scope="col">機器</th>
            <th scope="col">操作</th>
            <th scope="col">書こうとした値</th>
            <th scope="col">区分</th>
            <th scope="col">理由</th>
            <th scope="col">回数</th>
            <th scope="col">所要時間</th>
            <th scope="col">監査 id</th>
          </tr>
        </thead>
        <tbody>
          {#each entries as entry (entry.key)}
            {@const line = entry.line}
            {#if entry.kind === "tag"}
              <tr class="tag-row" data-operation-history-tag-row={line.seq}>
                <td>{line.time}</td>
                <td>{line.user}</td>
                <td>{entry.line.terminal}</td>
                <td>{line.equipment}</td>
                <td>{line.operation}</td>
                <td></td>
                <td data-operation-history-outcome-text>{line.outcome}</td>
                <td class="reason">{line.reason}</td>
                <td></td>
                <td></td>
                <td></td>
              </tr>
            {:else}
              <tr data-operation-history-row={line.seq}>
                <td>{line.time}</td>
                <td>{line.user}</td>
                <td></td>
                <td>{line.equipment}</td>
                <td>{line.operation}</td>
                <td>{line.value}</td>
                <td data-operation-history-outcome-text>{line.outcome}</td>
                <td>{line.reason}</td>
                <td data-operation-history-repeat>{line.repeat}</td>
                <td>{line.duration}</td>
                <td>{line.auditId}</td>
              </tr>
            {/if}
          {:else}
            {#if loaded && emptyText}
              <tr data-operation-history-empty
                ><td colspan="11">{emptyText}</td></tr
              >
            {/if}
          {/each}
        </tbody>
      </table>
    </div>
    <!-- 上限は「さらに読む」と関わらず初めから出す（#495 オーナー）。 -->
    {#if tagTruncated}
      <p class="note" data-operation-history-tag-truncated>
        {TAG_HISTORY_TRUNCATED_TEXT}
      </p>
    {/if}
    {#if nextBeforeSeq !== null}
      <button
        type="button"
        disabled={busy}
        onclick={() => load(true)}
        data-operation-history-more>さらに読む</button
      >
    {/if}
  </div>
</Modal>

<style>
  .operation-history {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 0.5rem;
  }
  .outcomes {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 0.75rem;
    margin: 0;
    padding: 0.25rem 0.5rem;
    border: 1px solid var(--banto-border);
    font-size: 0.85rem;
  }
  .outcomes label {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .note {
    margin: 0;
    font-size: 0.85rem;
    color: var(--banto-text-muted, var(--banto-text));
  }
  .tag-outcome {
    font-weight: 600;
  }
  /* 札の行: 区分の列の「札: …」の文字に加え、左の線で分ける。 */
  .tag-row td:first-child {
    border-left: 3px solid var(--banto-warning, #d97706);
  }
  .tag-row .reason {
    white-space: normal;
    min-width: 12rem;
  }
  .table-wrap {
    max-height: 55vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  th,
  td {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.4rem;
    text-align: left;
    white-space: nowrap;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
</style>
