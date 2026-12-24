<script lang="ts">
  import type { EditCommand } from "../editor";
  import { placementLabel } from "../placement-label";
  import type { Screen, SymbolDefinition } from "../project";
  import type { ScreenTemplateInstance } from "../screen-template";
  // 表示中の行のページで隠す部品（#536 T4）。隠すのは選んでいる部品、出すのは一覧から。
  let {
    screen,
    symbols,
    row,
    selectedIds,
    disabled,
    edit,
  }: {
    screen: Screen;
    symbols: SymbolDefinition[];
    row: ScreenTemplateInstance;
    selectedIds: readonly string[];
    disabled: boolean;
    edit: (command: EditCommand) => boolean;
  } = $props();
  const hidden = $derived(new Set(row.hiddenObjectIds));
  const hiddenObjects = $derived(
    screen.objects.filter((object) => hidden.has(object.id)),
  );
  const target = $derived(
    screen.objects
      .filter(({ id }) => selectedIds.includes(id) && !hidden.has(id))
      .map(({ id }) => id),
  );
  const set = (objectIds: string[], hide: boolean) =>
    edit({
      type: "set-template-hidden",
      screenId: screen.id,
      rowId: row.id,
      objectIds,
      hidden: hide,
    });
</script>

<div class="hidden-parts" role="group" aria-label="このページで隠す部品">
  <button
    type="button"
    disabled={disabled || !target.length}
    title="選んだ部品を、このページだけに出さないようにします。ほかのページには出ます"
    onclick={() => set(target, true)}>選んだ部品をこのページで隠す</button
  >
  {#if hiddenObjects.length}
    <details>
      <summary>隠した部品 {hiddenObjects.length} 個</summary>
      <ul>
        {#each hiddenObjects as object (object.id)}
          {@const label = placementLabel(object, symbols)}
          <li>
            <span>{label}</span>
            <button
              type="button"
              {disabled}
              aria-label={`「${label}」をこのページに出す`}
              onclick={() => set([object.id], false)}>出す</button
            >
          </li>
        {/each}
      </ul>
      <button
        type="button"
        {disabled}
        onclick={() =>
          set(
            hiddenObjects.map(({ id }) => id),
            false,
          )}>すべて出す</button
      >
    </details>
  {/if}
</div>

<style>
  .hidden-parts {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 6px 12px;
    margin-bottom: 6px;
    font-size: 12px;
    color: var(--banto-text);
  }
  summary {
    padding: 4px 0;
    cursor: pointer;
  }
  ul {
    max-height: 22vh;
    margin: 0 0 6px;
    padding: 0;
    overflow: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 2px 0;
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
