<script lang="ts">
  import type { Automation, AutomationAction } from "../../lib/automations";
  import {
    groupProblemText,
    notTriedText,
    readFailedText,
    resendText,
    trialValueText,
    tryErrorText,
    type BatchTrial,
    type BatchTry,
  } from "./batch-trial";

  /**
   * 作業タブ「自動の処理」の「バッチ記録の確かめ」の節（S10b B4-2）。保存した
   * Project が変わったら、親が作り直す（前の結果を今の定義の結果として出さない）。
   */
  let {
    attempt,
    fileId,
    projectDigest,
    automations,
  }: {
    attempt: BatchTry;
    fileId: number;
    projectDigest: string;
    /** 保存済みの Project の処理。 */
    automations: readonly Automation[];
  } = $props();

  type Batch = Automation & {
    action: Extract<AutomationAction, { kind: "batchRecord" }>;
  };
  const batches = $derived(
    automations.filter(
      (row): row is Batch => row.action.kind === "batchRecord",
    ),
  );
  let trying = $state<string | null>(null);
  let result = $state.raw<{
    row: Batch;
    trial: BatchTrial | null;
    issue: string;
  } | null>(null);

  async function check(row: Batch) {
    if (trying) return;
    trying = row.id;
    result = null;
    try {
      const answer = await attempt(fileId, projectDigest, row.id);
      result =
        answer.kind === "tried"
          ? { row, trial: answer.trial, issue: "" }
          : { row, trial: null, issue: notTriedText(answer) };
    } catch (error) {
      result = { row, trial: null, issue: tryErrorText(error) };
    } finally {
      trying = null;
    }
  }
</script>

{#if batches.length}
  <section class="trial" aria-label="バッチ記録の確かめ">
    <h3>バッチ記録の確かめ</h3>
    <p class="hint">
      保存した定義を Hub の DB Command と照らし、タグを PLC から 1
      回読んでみます。PLC にも DB にも書きません。適用の前に確かめてください。
    </p>
    <ul class="batches">
      {#each batches as row (row.id)}
        <li>
          <span>{row.name}（{row.action.command}）</span>
          <button
            type="button"
            aria-label={`${row.name} を確かめる`}
            disabled={trying !== null}
            onclick={() => check(row)}
            >{trying === row.id ? "確かめています…" : "確かめる"}</button
          >
        </li>
      {/each}
    </ul>
    {#if result}
      {@const { row, trial, issue } = result}
      <div class="result" role="status" data-batch-trial={row.id}>
        <h4>「{row.name}」の結果</h4>
        {#if !trial}
          <p class="notice">{issue}</p>
        {:else}
          {#if trial.database.kind === "fits"}
            <p class="notice success" data-batch-trial-database="fits">
              DB Command と合っています（記録の名前 {trial.database
                .recordName}・版 {trial.database.contractVersion}）。
            </p>
            <p class="hint" data-batch-trial-resend={trial.database.resend}>
              {resendText(trial.database.resend)}
            </p>
          {:else}
            <div class="notice" data-batch-trial-database="differs">
              <p>DB Command と合いません。このままでは適用できません。</p>
              <ul>
                {#each trial.database.problems as problem, index (index)}
                  <li>{problem}</li>
                {/each}
              </ul>
            </div>
          {/if}
          {#if trial.read.kind === "failed"}
            <p class="notice" data-batch-trial-read="failed">
              {readFailedText(trial.read.reason)}
            </p>
          {:else}
            {@const read = trial.read}
            {@const refused = read.groups.filter((group) => group.problem)}
            {#if refused.length}
              <div class="notice" data-batch-trial-read="refused">
                <p>
                  PLC への要求 {read.groups.length} 回のうち {refused.length}
                  回が読めません。このままでは、合図が来ても記録できません。
                </p>
                {#each read.groups as group, index (index)}
                  {#if group.problem}
                    <p>{index + 1} 回目: {groupProblemText(group.problem)}。</p>
                    <details>
                      <summary
                        >{index + 1} 回目のタグ（{group.tags.length} 件）</summary
                      >
                      <p class="tags">{group.tags.join("、")}</p>
                    </details>
                  {/if}
                {/each}
              </div>
            {:else}
              <p class="notice success" data-batch-trial-read="read">
                PLC への要求 {read.groups.length} 回で、すべてのタグを読めました。
              </p>
            {/if}
            {@const rows = [
              { column: "（バッチの識別）", ...read.batchId },
              ...read.values.map((value, at) => ({
                ...value,
                column: row.action.values[at]?.column ?? "",
              })),
            ]}
            {@const misfits = rows.filter((value) => value.fits === false)}
            {#if misfits.length}
              <p class="notice" data-batch-trial-misfits>
                今の値が列に入らないものがあります: {misfits
                  .map((value) => value.column)
                  .join("、")}。要求のときもこの値なら、記録せずに「失敗」を PLC
                に返します。
              </p>
            {/if}
            <details>
              <summary>読んだ値（{read.values.length} 列）</summary>
              <div class="scroll">
                <table aria-label="読んだ値">
                  <thead
                    ><tr
                      ><th scope="col">列</th><th scope="col">タグ</th><th
                        scope="col">今の値</th
                      ></tr
                    ></thead
                  >
                  <tbody>
                    {#each rows as value, index (index)}
                      <tr class:misfit={value.fits === false}
                        ><th scope="row">{value.column}</th><td>{value.tag}</td
                        ><td
                          >{trialValueText(value.value)}{value.fits === false
                            ? "（列に入りません）"
                            : ""}</td
                        ></tr
                      >
                    {/each}
                  </tbody>
                </table>
              </div>
            </details>
          {/if}
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .trial {
    display: grid;
    gap: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 8px 12px;
    margin-top: 12px;
    min-width: 0;
  }
  .result {
    display: grid;
    gap: 8px;
    min-width: 0;
  }
  h3,
  h4 {
    margin: 0;
    font-size: 14px;
  }
  h4 {
    font-size: 13px;
  }
  button {
    padding: 6px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .batches {
    display: grid;
    gap: 6px;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .batches li {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    word-break: break-all;
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
    margin: 0;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
    word-break: break-word;
  }
  .notice.success {
    border-left-color: var(--banto-success, #16a34a);
  }
  .notice p {
    margin: 0 0 4px;
  }
  .notice ul {
    max-height: 200px;
    overflow: auto;
    margin: 0;
    padding-left: 1.2rem;
    font-size: 12px;
  }
  summary {
    cursor: pointer;
    font-size: 12px;
  }
  .tags {
    max-height: 120px;
    overflow: auto;
    font-size: 12px;
    word-break: break-all;
  }
  .scroll {
    max-height: 240px;
    overflow: auto;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    margin-top: 6px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th,
  td {
    padding: 4px 6px;
    text-align: left;
    font-weight: normal;
    border-bottom: 1px solid var(--banto-border);
    word-break: break-all;
  }
  .misfit {
    background: var(--banto-primary-tint);
  }
</style>
