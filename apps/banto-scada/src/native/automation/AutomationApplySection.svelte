<script lang="ts">
  import { Modal } from "@banto/ui";
  import { onDestroy, untrack } from "svelte";
  import BatchTrialSection from "./BatchTrialSection.svelte";
  import {
    APPLY_READ_TIMEOUT_MS,
    applyAnswerMessage,
    applyBlocked,
    applyComparison,
    applyDiff,
    applyErrorMessage,
    comparisonText,
    readErrorText,
    reappliesBatches,
    savedRefusalText,
    type ApplyDiff,
    type ApplyMessage,
    type ApplyView,
    type AutomationApplyPort,
  } from "./automation-apply";
  import {
    createReader,
    executionText,
    timeText,
    type Reader,
  } from "./automations";

  /**
   * 作業タブ「自動の処理」の「server への適用」の節（S10b A3-3）。保存済みの
   * Project の処理と server の適用中の処理を比べ、違いを確かめてから 1 回だけ送る。
   */
  let {
    port,
    fileId,
    saves,
    unsaved,
  }: {
    port: AutomationApplyPort;
    /** 保存済みの Project のファイル（未保存なら null）。 */
    fileId: number | null;
    /** 保存・読込のたびに進む。 */
    saves: number;
    unsaved: boolean;
  } = $props();

  let view = $state.raw<ApplyView | null>(null);
  let issue = $state<string | null>(null);
  let reading = $state(false);
  let applying = $state(false);
  let message = $state.raw<ApplyMessage | null>(null);
  /** 確かめに出したもの。送るのはこのファイル・digest・版・適用先だけ。 */
  let confirm = $state.raw<{
    fileId: number;
    digest: string;
    revision: number;
    hubId: string;
    otherHub: boolean;
    otherProject: boolean;
    again: boolean;
    diff: ApplyDiff;
    open: number;
  } | null>(null);

  let reader: Reader | null = null;
  function read() {
    reader?.cancel();
    reader = null;
    const file = fileId;
    if (file === null) {
      view = null;
      issue = null;
      reading = false;
      return;
    }
    reading = true;
    reader = createReader(
      () => port.read(file),
      (answer) => {
        reading = false;
        if ("value" in answer) {
          view = answer.value;
          issue = null;
        } else {
          // 前に読めたものを、今の状態として出さない。
          view = null;
          issue = readErrorText(answer.error);
        }
      },
      APPLY_READ_TIMEOUT_MS,
    );
    reader.ask();
  }
  onDestroy(() => reader?.cancel());

  let shownFile: number | null = null;
  $effect(() => {
    const file = fileId;
    void saves;
    untrack(() => {
      // 保存し直した・別のファイルになった: 前の内容で確かめたものは送らない。
      confirm = null;
      view = null;
      if (file !== shownFile) {
        shownFile = file;
        message = null;
      }
      read();
    });
  });

  const comparison = $derived(view ? applyComparison(view) : null);
  const blocked = $derived(applyBlocked(view));
  const applied = $derived(view?.status.applied ?? null);
  const open = $derived(view?.status.openExecutions ?? []);
  const diffRows = $derived(
    confirm
      ? ([
          ["追加", confirm.diff.added],
          ["変更", confirm.diff.changed],
          ["削除", confirm.diff.removed],
        ] as const)
      : [],
  );

  function press() {
    if (!view || view.saved.kind !== "saved" || blocked || applying) return;
    const { hubId } = view.status;
    if (fileId === null || !hubId) return;
    message = null;
    const { saved } = view.saved;
    confirm = {
      fileId,
      digest: saved.projectDigest,
      revision: applied?.revision ?? 0,
      hubId,
      otherHub: view.status.onAppliedHub === false,
      otherProject: comparison === "otherProject",
      again: reappliesBatches(view),
      diff: applyDiff(applied?.automations ?? [], saved.automations),
      open: open.length,
    };
  }

  async function send() {
    const pending = confirm;
    confirm = null;
    if (!pending || applying) return;
    applying = true;
    let next: ApplyMessage;
    try {
      next = applyAnswerMessage(
        await port.apply(
          pending.fileId,
          pending.digest,
          pending.revision,
          pending.hubId,
        ),
      );
    } catch (error) {
      next = applyErrorMessage(error);
    } finally {
      applying = false;
    }
    // 待つ間に別の Project を開いていたら、その画面に前の結果を出さない。
    if (pending.fileId === fileId) message = next;
    read();
  }
</script>

<section class="apply" aria-label="server への適用">
  <h3>server への適用</h3>
  <p class="hint">
    保存しただけでは動きません。適用すると、画面を閉じていても、アプリが動いている間は
    server が処理を動かします。
  </p>
  {#if unsaved}
    <p class="hint" data-automation-apply-unsaved>
      保存していない変更があります。適用するのは、保存した Project の処理です。
    </p>
  {/if}
  {#if fileId === null}
    <p class="hint">{savedRefusalText("unknownFile")}</p>
  {:else if issue}
    <p class="notice" role="alert">{issue}</p>
  {:else if view}
    <dl class="facts">
      <dt>今の Hub</dt>
      <dd data-automation-hub>
        {view.status.hubId ??
          "つながっていません（つながってから「読み直す」を押すと、適用できます）"}
      </dd>
      {#if comparison}
        <dt>保存した Project と</dt>
        <dd data-automation-comparison={comparison}>
          {comparisonText(comparison)}
        </dd>
      {/if}
      {#if applied}
        {@const enabled = applied.automations.filter((row) => row.enabled)}
        <dt>適用中</dt>
        <dd data-automation-applied>
          版 {applied.revision}・処理 {applied.automations.length} 件（有効
          {enabled.length} 件）
        </dd>
        <dt>適用した人・時刻</dt>
        <dd>{applied.appliedBy}・{timeText(applied.appliedAtMs)}</dd>
        <dt>適用した Hub</dt>
        <dd>{applied.hubId}</dd>
      {/if}
    </dl>
    {#if view.saved.kind === "refused"}
      <p class="notice" role="note">{savedRefusalText(view.saved.reason)}</p>
    {/if}
    {#if open.length}
      <div data-automation-open>
        <p class="hint">
          受付中の実行。適用しても、前の定義のまま最後まで続けます。
        </p>
        <ul>
          {#each open as row (row.runId)}
            <li>{row.automationName}: {executionText(row)}</li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else}
    <p class="hint">server の状態を読み込み中です。</p>
  {/if}
  <div class="row">
    <button
      type="button"
      disabled={!!blocked || applying}
      title={blocked ?? undefined}
      onclick={press}>{applying ? "適用中…" : "server へ適用"}</button
    >
    <button
      type="button"
      disabled={reading || applying || fileId === null}
      onclick={read}>読み直す</button
    >
  </div>
  {#if message}
    <p
      class="notice {message.tone}"
      role={message.tone === "error" ? "alert" : "status"}
      data-automation-apply-message={message.tone}
    >
      {message.text}
    </p>
  {/if}
</section>

{#if fileId !== null && view?.saved.kind === "saved"}
  {@const { saved } = view.saved}
  {#key `${fileId}:${saves}:${saved.projectDigest}`}
    <BatchTrialSection
      attempt={port.tryBatch}
      {fileId}
      projectDigest={saved.projectDigest}
      automations={saved.automations}
    />
  {/key}
{/if}

<Modal
  open={!!confirm}
  title="自動の処理を server へ適用しますか"
  width="520px"
  onclose={() => (confirm = null)}
>
  {#if confirm}
    <div class="confirm" data-automation-apply-confirm>
      {#if confirm.otherProject}
        <p>
          今は別の Project の処理が適用されています。適用すると、すべてこの
          Project の処理に入れ替わります。
        </p>
      {/if}
      {#if confirm.otherHub}
        <p>
          適用先の Hub は、今の定義を適用したときの Hub
          と違います。適用すると、この Hub のタグで動きます。
        </p>
      {/if}
      {#if confirm.again}
        <p data-automation-confirm-again>
          処理は適用中のものと同じです。バッチ記録の DB Command
          の版と列の型を、今の Hub から取り直します。DB
          の側で変えた内容が正しいことを確かめてから、適用してください。
        </p>
      {/if}
      <dl class="facts">
        <dt>適用先の Hub</dt>
        <dd data-automation-confirm-hub>{confirm.hubId}</dd>
        {#each diffRows as [label, names] (label)}
          <dt>{label}</dt>
          <dd>
            {names.length} 件{names.length ? `（${names.join("、")}）` : ""}
          </dd>
        {/each}
      </dl>
      <p>
        {confirm.diff.enabled
          ? `適用すると、有効な処理 ${confirm.diff.enabled} 件が、合図に応じて自動で動きます。`
          : "有効な処理はありません。適用すると、自動の処理は動きません。"}
      </p>
      <p class="hint">
        新しく足した処理と有効にした処理は、今立っている合図では動きません。止めてある処理は、適用しても止まったままです。
      </p>
      {#if confirm.open}
        <p class="hint">
          受付中の実行 {confirm.open} 件は、前の定義のまま最後まで続けます。
        </p>
      {/if}
      <div class="row">
        <button type="button" onclick={send}>適用</button>
        <button type="button" onclick={() => (confirm = null)}
          >キャンセル</button
        >
      </div>
    </div>
  {/if}
</Modal>

<style>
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
  .apply {
    display: grid;
    gap: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 8px 12px;
    margin-top: 12px;
    min-width: 0;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 2px 12px;
    margin: 0;
    font-size: 12px;
  }
  .facts dd {
    margin: 0;
    word-break: break-all;
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
    margin: 0;
  }
  ul {
    margin: 0;
    padding-left: 1.2rem;
    font-size: 12px;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .notice.success {
    border-left-color: var(--banto-success, #16a34a);
  }
  .confirm {
    display: grid;
    gap: 0.75rem;
  }
  .confirm p {
    margin: 0;
  }
</style>
