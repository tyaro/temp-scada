<script lang="ts">
  import type { ScreenTemplate } from "../screen-template";
  // ひな形のキャンバスに、どの行の値を出すか（#536 T1c）。編集するのは常にひな形。
  let {
    template,
    rowId,
    pageNames,
    onchange,
  }: {
    template: ScreenTemplate;
    rowId: string | null;
    /** ページの id → 置き換えた後の名前。 */
    pageNames: ReadonlyMap<string, string>;
    onchange: (rowId: string | null) => void;
  } = $props();
</script>

<label
  ><span>表示する行</span><select
    class="banto-field-control"
    value={rowId ?? ""}
    onchange={(event) => onchange(event.currentTarget.value || null)}
    ><option value="">引数のまま</option>
    {#each template.instances as row, index (row.id)}<option value={row.id}
        >{index + 1}: {pageNames.get(row.id)}</option
      >{/each}</select
  ></label
>

<style>
  label {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
    font-size: 12px;
    color: var(--banto-text);
  }
  select {
    max-width: 320px;
    padding: 3px 6px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface);
    color: var(--banto-text);
    font: inherit;
  }
</style>
