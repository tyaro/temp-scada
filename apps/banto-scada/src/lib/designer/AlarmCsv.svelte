<script lang="ts">
  import { MAX_ALARM_DEFINITIONS } from "../alarms";
  import { downloadBlob } from "../download";
  import { applyCommand, type EditCommand } from "../editor";
  import { decodeIoCsv, parseIoCsv } from "../equipment-io-csv";
  import type { Project } from "../project";
  import {
    ALARM_CSV_FILE_NAME,
    alarmCsv,
    MAX_ALARM_CSV_BYTES,
    planAlarmCsv,
    type AlarmCsvChange,
  } from "./alarm-csv";
  // 警報の定義の CSV の書き出しと取り込み（#480）。取り込みは、足す・変わる定義と
  // 問題を示してから、利用者が確定する。
  let {
    project,
    disabled,
    tags,
    settled,
    edit,
  }: {
    project: Project;
    disabled: boolean;
    tags?: readonly { externalName: string; type: string }[];
    /** 未適用の入力を片付けてから行う。 */
    settled: (run: () => void) => void;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const PROBLEMS_SHOWN = 100;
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
    read && planAlarmCsv(project, read.header, read.records, tags),
  );
  const command = $derived.by((): EditCommand | null =>
    plan?.definitions.length && !plan.problems.length
      ? { type: "import-alarm-definitions", definitions: plan.definitions }
      : null,
  );
  // 適用したときの検査（小札が指す限界を消す変更など）も、確定の前に済ませる。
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
  /** 確かめている間に定義が変わり、示した内容と違ったときの案内。 */
  let notice = $state("");
  function cancel() {
    reading++;
    read = null;
    error = "";
    notice = "";
  }
  const save = () =>
    downloadBlob(
      new Blob([alarmCsv(project)], { type: "text/csv;charset=utf-8" }),
      ALARM_CSV_FILE_NAME,
    );
  async function open(file: File) {
    cancel();
    const generation = reading;
    if (file.size > MAX_ALARM_CSV_BYTES) {
      error = `CSV が大きすぎます（${MAX_ALARM_CSV_BYTES / 1024 / 1024}MB まで）。`;
      return;
    }
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      if (generation !== reading) return;
      const { text, encoding } = decodeIoCsv(bytes);
      const [header, ...records] = parseIoCsv(text, MAX_ALARM_DEFINITIONS);
      if (!header || !records.length) {
        error = "CSV に見出し行とデータ行がありません。";
        return;
      }
      read = { fileName: file.name, encoding, header: header.fields, records };
    } catch (cause) {
      if (generation !== reading) return;
      error = `CSV を読めません: ${cause instanceof Error ? cause.message : String(cause)}`;
    }
  }
  function confirm() {
    const before = JSON.stringify(plan);
    settled(() => {
      if (JSON.stringify(plan) !== before)
        notice =
          "警報の定義が変わりました。内容を確かめて、もう一度取り込んでください。";
      else if (command && !problems.length && edit(command)) cancel();
    });
  }
  const detail = ({ fields }: AlarmCsvChange) =>
    fields
      .map(
        ({ label, from, to }) =>
          `${label} ${from || "（空）"}→${to || "（空）"}`,
      )
      .join("、");
</script>

<div class="csv">
  <button
    type="button"
    disabled={disabled || !project.alarms?.definitions.length}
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
    aria-label="警報の定義の CSV"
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
        <p data-alarm-csv-summary>
          足す警報 {plan.added.length} 件・変わる警報 {plan.changed.length} 件・同じ警報
          {plan.unchanged} 件。CSV に無い {plan.kept} 件はそのまま残ります。
        </p>
        {#if plan.changed.length}
          <details>
            <summary>変わる警報の内容</summary>
            <ul>
              {#each plan.changed as change, index (index)}
                <li><b>{change.name}</b>: {detail(change)}</li>
              {/each}
            </ul>
          </details>
        {/if}
        {#if plan.added.length}
          <details>
            <summary>足す警報の名前</summary>
            <ul>
              {#each plan.added as { name }, index (index)}<li>
                  {name}
                </li>{/each}
            </ul>
          </details>
        {/if}
      {/if}
      {#if plan.notes.length}
        <ul aria-label="CSV の名前の違い">
          {#each plan.notes as note (note)}<li>{note}</li>{/each}
        </ul>
      {/if}
      {#if plan.ignored.length}
        <p>使わない列: {plan.ignored.join("、")}</p>
      {/if}
      {#if problems.length}
        <p class="problem" role="alert">
          {problems.length} 件の問題があるので取り込めません。CSV を直して、もう一度選んでください。
        </p>
        <ul class="problem" aria-label="CSV の問題">
          {#each problems.slice(0, PROBLEMS_SHOWN) as problem, index (index)}
            <li>{problem}</li>
          {/each}
          {#if problems.length > PROBLEMS_SHOWN}
            <li>ほか {problems.length - PROBLEMS_SHOWN} 件</li>
          {/if}
        </ul>
      {/if}
      {#if notice}<p role="status">{notice}</p>{/if}
      <button
        type="button"
        disabled={disabled || !command || !!problems.length}
        onclick={confirm}>取り込む</button
      >
      <button type="button" onclick={cancel}>やめる</button>
    </div>
  {/if}
</div>

<style>
  .csv,
  .import {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .import {
    flex-basis: 100%;
    padding: 6px 10px;
    border: 1px solid var(--banto-primary);
    border-radius: 6px;
    font-size: 12px;
  }
  strong,
  p,
  details,
  ul {
    flex-basis: 100%;
    margin: 0;
    overflow-wrap: anywhere;
  }
  ul {
    max-height: 24vh;
    padding-left: 20px;
    overflow: auto;
  }
  .problem {
    color: var(--banto-danger);
  }
</style>
