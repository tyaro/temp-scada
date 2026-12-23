<script lang="ts">
  import { untrack } from "svelte";
  import type { Project } from "../project";
  import type { ScreenTemplate } from "../screen-template";
  import {
    sameTypeEquipment,
    suggestTemplateEquipment,
    templateEquipmentProblem,
  } from "./template-equipment";
  // 行を足す・機器の列を足すときに、行ごとの機器を選ぶ欄（#536 T2）。書込みの宛先に
  // なるので、候補は入れておくが、決めるのは利用者が確定のボタンを押したとき。
  let {
    project,
    template,
    title,
    fields,
    confirm,
    disabled,
    onconfirm,
    oncancel,
  }: {
    project: Project;
    template: ScreenTemplate;
    title: string;
    /** `from` はひな形に置いた機器。選んだ機器は `key` ごとに返す。 */
    fields: { key: string; label: string; from: string }[];
    confirm: string;
    disabled: boolean;
    onconfirm: (chosen: Record<string, string>) => void;
    oncancel: () => void;
  } = $props();
  let chosen = $state(
    untrack(() => suggestTemplateEquipment(project, template, fields)),
  );
  const complete = $derived(fields.every(({ key }) => chosen[key]));
  const problem = $derived(
    templateEquipmentProblem(project, template, fields, chosen),
  );
</script>

<div class="picker" role="group" aria-label={title}>
  <strong>{title}</strong>
  {#each fields as { key, label, from } (key)}
    <label
      ><span>{label}</span>
      <select class="banto-field-control" {disabled} bind:value={chosen[key]}>
        <option value="">（選んでください）</option>
        {#each sameTypeEquipment(project, from) as item (item.id)}
          <option value={item.id}>{item.code} {item.name}</option>
        {/each}
      </select></label
    >
  {/each}
  <button
    type="button"
    disabled={disabled || !complete || !!problem}
    onclick={() => onconfirm({ ...chosen })}>{confirm}</button
  >
  <button type="button" onclick={oncancel}>やめる</button>
  {#if problem}
    <p class="problem" role="alert">{problem}</p>
  {:else if !complete}
    <p>
      同じ種別の空いている機器が足りないときは、機器台帳で機器を足してください。
    </p>
  {/if}
</div>

<style>
  .picker {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
    margin: 6px 0;
    padding: 6px 10px;
    border: 1px solid var(--banto-primary);
    border-radius: 4px;
  }
  label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  p {
    flex-basis: 100%;
    margin: 0;
    color: var(--banto-text-muted);
  }
  .problem {
    color: var(--banto-danger);
  }
  select,
  button {
    padding: 4px 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
  }
  button {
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
