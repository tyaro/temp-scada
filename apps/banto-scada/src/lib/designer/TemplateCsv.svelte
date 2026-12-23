<script lang="ts">
  import { downloadBlob } from "../download";
  import { applyCommand, type EditCommand } from "../editor";
  import { decodeIoCsv, parseIoCsv } from "../equipment-io-csv";
  import type { Project, Screen } from "../project";
  import type { ScreenTemplate } from "../screen-template";
  import {
    MAX_TEMPLATE_CSV_BYTES,
    MAX_TEMPLATE_CSV_RECORDS,
    planTemplateCsv,
    templateCsv,
    templateCsvFileName,
  } from "./template-csv";
  // ひな形の表の CSV の書き出しと取り込み（#536 T3）。取り込みは、足す行・変わる行の数と
  // 問題を示してから、利用者が確定する。
  let {
    project,
    screen,
    template,
    disabled,
    settled,
    edit,
  }: {
    project: Project;
    screen: Screen;
    template: ScreenTemplate;
    disabled: boolean;
    /** 未適用の入力を片付けてから行う。 */
    settled: (run: () => void) => void;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const PROBLEMS_SHOWN = 20;
  let input = $state<HTMLInputElement>();
  let error = $state("");
  let read = $state.raw<{
    fileName: string;
    encoding: string;
    header: string[];
    records: { line: number; fields: string[] }[];
  } | null>(null);
  /** 読込み中の CSV の世代。新しい読込みと「やめる」が、前の結果を捨てる。 */
  let reading = 0;
  const plan = $derived(
    read && planTemplateCsv(project, template, read.header, read.records),
  );
  const command = $derived.by((): EditCommand | null =>
    plan?.rows.length && !plan.problems.length
      ? { type: "import-template-rows", screenId: screen.id, rows: plan.rows }
      : null,
  );
  // 適用したときの検査（機器の重なり、置き換えた後のタグ名など）も、確定の前に済ませる。
  const refused = $derived.by(() => {
    if (!command) return null;
    try {
      applyCommand(project, command, "edit");
      return null;
    } catch (cause) {
      return cause instanceof Error ? cause.message : String(cause);
    }
  });
  const problems = $derived([
    ...(plan?.problems ?? []),
    ...(refused ? [refused] : []),
  ]);
  /** 確かめている間に表が変わり、示した件数と違ったときの案内。 */
  let notice = $state("");
  function cancel() {
    reading++;
    read = null;
    error = "";
    notice = "";
  }
  function save() {
    downloadBlob(
      new Blob([templateCsv(project, screen, template)], {
        type: "text/csv;charset=utf-8",
      }),
      templateCsvFileName(screen.name),
    );
  }
  async function open(file: File) {
    cancel();
    const generation = reading;
    if (file.size > MAX_TEMPLATE_CSV_BYTES) {
      error = `CSV が大きすぎます（${MAX_TEMPLATE_CSV_BYTES / 1024 / 1024}MB まで）。`;
      return;
    }
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (generation !== reading) return;
      const { text, encoding } = decodeIoCsv(bytes);
      const [header, ...records] = parseIoCsv(text, MAX_TEMPLATE_CSV_RECORDS);
      if (!header || !records.length) {
        error = "CSV に見出し行とデータ行がありません。";
        return;
      }
      read = {
        fileName: file.name,
        encoding,
        header: header.fields,
        records,
      };
    } catch (cause) {
      if (generation !== reading) return;
      error = `CSV を読めません: ${cause instanceof Error ? cause.message : String(cause)}`;
    }
  }
  function confirm() {
    // 片付けた入力で表が変わると、示した件数と違うことがある。そのときは適用せずに示し直す。
    const shown = JSON.stringify(plan);
    settled(() => {
      if (JSON.stringify(plan) !== shown)
        notice =
          "表が変わりました。件数を確かめて、もう一度取り込んでください。";
      else if (command && !problems.length && edit(command)) cancel();
    });
  }
</script>

<button
  type="button"
  disabled={disabled || !template.instances.length}
  onclick={() => settled(save)}>CSV に書き出す</button
>
<button type="button" {disabled} onclick={() => input?.click()}
  >CSV を取り込む</button
>
<input
  bind:this={input}
  hidden
  type="file"
  accept=".csv,text/csv"
  aria-label="ひな形の表の CSV"
  onchange={(event) => {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (file) void open(file);
  }}
/>
{#if error}<p class="problem" role="alert">{error}</p>{/if}
{#if read && plan}
  <div class="import" role="group" aria-label="CSV の取り込みの確認">
    <strong>{read.fileName}（{read.encoding}）</strong>
    {#if !plan.problems.length}
      <span data-template-csv-summary
        >足す行 {plan.added} 件・変わる行 {plan.changed} 件・同じ行 {plan.unchanged}
        件。CSV に無い {plan.kept} 行はそのまま残ります。</span
      >
    {/if}
    <button
      type="button"
      disabled={disabled || !command || !!problems.length}
      onclick={confirm}>取り込む</button
    >
    <button type="button" onclick={cancel}>やめる</button>
    {#if notice}<p role="status">{notice}</p>{/if}
    {#if plan.ignored.length}
      <p>使わない列: {plan.ignored.join("、")}</p>
    {/if}
    {#if problems.length}
      <ul class="problem" role="alert">
        {#each problems.slice(0, PROBLEMS_SHOWN) as problem, index (index)}
          <li>{problem}</li>
        {/each}
        {#if problems.length > PROBLEMS_SHOWN}
          <li>ほか {problems.length - PROBLEMS_SHOWN} 件</li>
        {/if}
      </ul>
    {/if}
  </div>
{/if}

<style>
  .import {
    display: flex;
    flex-basis: 100%;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
    padding: 6px 10px;
    border: 1px solid var(--banto-primary);
    border-radius: 4px;
  }
  p,
  ul {
    flex-basis: 100%;
    margin: 0;
    color: var(--banto-text-muted);
  }
  ul {
    max-height: 20vh;
    padding-left: 20px;
    overflow: auto;
  }
  .problem {
    color: var(--banto-danger);
  }
  button {
    padding: 4px 9px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
    white-space: nowrap;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    border-color: var(--banto-primary);
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
</style>
