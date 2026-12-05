<script lang="ts">
  import EquipmentOperationRows from "./EquipmentOperationRows.svelte";
  import EquipmentFaceplatePanel from "./EquipmentFaceplatePanel.svelte";
  import { equipmentFaceplatePanel } from "../faceplate-panel";
  import { operationRows } from "../operation";
  import type {
    OperationHost,
    OperationPlacement,
  } from "../operation-faceplate";
  import type { EquipmentContext } from "../symbol-slots";
  import type { Project } from "../project";
  import { equipmentTuningTable, type TuningTab } from "../tuning-table";

  /**
   * チューニングの窓の中身（instrument-faceplate §3、#311 F5a）。左に項目の表
   * （基本・全体のタブと選んだ行の説明）、右に小窓と同じ盤面と「閉じる」。
   * 中央のトレンドの列は F6、セルからの書込みは F5b で足す。
   */
  let {
    equipmentId,
    project,
    equipmentContext,
    operations,
    placement = null,
    onclose,
  }: {
    equipmentId: string;
    project: Project;
    equipmentContext: EquipmentContext;
    /** 操作の host。あれば右の盤面は操作できる（引き継いだ配置で要求する）。 */
    operations?: OperationHost;
    /** 開いた小窓の配置。一覧から開いた小窓の「詳細」は無し（読むだけ）。 */
    placement?: OperationPlacement | null;
    onclose: () => void;
  } = $props();
  const uid = $props.id();
  const table = $derived(equipmentTuningTable(equipmentId, equipmentContext));
  const readOnlyPanel = $derived(
    operations
      ? undefined
      : equipmentFaceplatePanel(
          equipmentId,
          equipmentContext,
          operationRows(project, equipmentId),
        ),
  );
  let chosenTab = $state<TuningTab>();
  const tab = $derived(chosenTab ?? table?.initialTab ?? "all");
  const rows = $derived(table ? table[tab] : []);
  let chosenRow = $state<string>();
  const selected = $derived(
    rows.find((row) => row.name === chosenRow) ?? rows[0],
  );
  const tabs: { id: TuningTab; label: string }[] = [
    { id: "basic", label: "基本" },
    { id: "all", label: "全体" },
  ];
  function showTab(next: TuningTab) {
    chosenTab = next;
    chosenRow = undefined;
  }
  function tabKey(event: KeyboardEvent) {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    event.stopPropagation();
    const next = tab === "basic" ? "all" : "basic";
    showTab(next);
    document.getElementById(`${uid}-tab-${next}`)?.focus();
  }
  function rowKey(event: KeyboardEvent) {
    const step = (
      { ArrowUp: -1, ArrowDown: 1 } as Record<string, number | undefined>
    )[event.key];
    if (!step || !rows.length || event.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    const index = selected ? rows.indexOf(selected) : -1;
    const next = rows[Math.max(0, Math.min(rows.length - 1, index + step))];
    chosenRow = next.name;
    document
      .getElementById(`${uid}-row-${next.no}`)
      ?.scrollIntoView({ block: "nearest" });
  }
</script>

<div class="tuning">
  <section class="items" aria-label="項目の表">
    <div class="table-scroll">
      <table
        role="grid"
        tabindex="0"
        aria-label={`項目の表：${tab === "basic" ? "基本" : "全体"}`}
        aria-activedescendant={selected
          ? `${uid}-row-${selected.no}`
          : undefined}
        aria-readonly="true"
        onkeydown={rowKey}
      >
        <thead>
          <tr>
            <th scope="col" class="no">No.</th>
            <th scope="col">項目</th>
            <th scope="col" class="value">データ</th>
            <th scope="col">単位</th>
          </tr>
        </thead>
        <tbody>
          {#each rows as row (row.name)}
            <tr
              id={`${uid}-row-${row.no}`}
              data-tuning-row={row.name}
              aria-selected={row === selected}
              onclick={() => (chosenRow = row.name)}
            >
              <td class="no">{row.no}</td>
              <td>{row.label}</td>
              <td
                class="value"
                class:unavailable={row.state !== "good"}
                data-tuning-value>{row.value}</td
              >
              <td>{row.unit ?? ""}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !rows.length}
        <p class="empty">
          {tab === "basic"
            ? "基本の項目がありません。「全体」で全項目を見られます。"
            : "採用した項目がありません。"}
        </p>
      {/if}
    </div>
    <div
      role="tablist"
      aria-label="項目の表の範囲"
      tabindex="-1"
      onkeydown={tabKey}
    >
      {#each tabs as item (item.id)}
        <button
          type="button"
          role="tab"
          id={`${uid}-tab-${item.id}`}
          aria-selected={tab === item.id}
          tabindex={tab === item.id ? 0 : -1}
          onclick={() => showTab(item.id)}>{item.label}</button
        >
      {/each}
    </div>
    <p class="description" data-tuning-description aria-live="polite">
      {#if selected}
        <span class="description-label">{selected.label}</span
        >{selected.description ?? "説明はありません。"}
      {/if}
    </p>
  </section>
  <section class="panel" aria-label="盤面">
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scroll region for the faceplate.) -->
    <div
      class="panel-scroll"
      tabindex="0"
      role="region"
      aria-label="盤面をスクロール"
    >
      {#if operations}
        <EquipmentOperationRows
          {equipmentId}
          {project}
          {equipmentContext}
          host={operations}
          {placement}
        />
      {:else if readOnlyPanel}
        <EquipmentFaceplatePanel panel={readOnlyPanel} />
      {/if}
    </div>
    <div class="actions">
      <button type="button" data-tuning-close onclick={onclose}>閉じる</button>
    </div>
  </section>
</div>

<style>
  .tuning {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(240px, 320px);
    gap: 0;
  }
  section {
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .items {
    border-right: 1px solid var(--banto-border);
  }
  .table-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  table:focus-visible {
    outline: 2px solid var(--banto-primary);
    outline-offset: -2px;
  }
  th {
    position: sticky;
    top: 0;
    text-align: left;
    font-weight: 600;
    padding: 4px 8px;
    background: var(--banto-surface-subtle);
    border-bottom: 1px solid var(--banto-border);
  }
  td {
    padding: 3px 8px;
    border-bottom: 1px solid var(--banto-border);
    white-space: nowrap;
  }
  tbody tr {
    cursor: pointer;
  }
  tbody tr:hover {
    background: var(--banto-surface-subtle);
  }
  tbody tr[aria-selected="true"] {
    background: color-mix(in srgb, var(--banto-primary) 18%, transparent);
  }
  .no {
    width: 3em;
    text-align: right;
  }
  .value {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .unavailable {
    color: var(--banto-text-muted);
  }
  .empty {
    margin: 0.75rem;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
  }
  [role="tablist"] {
    display: flex;
    flex-shrink: 0;
    border-top: 1px solid var(--banto-border);
  }
  [role="tab"] {
    padding: 0.35rem 1rem;
    border: 0;
    border-top: 2px solid transparent;
    background: transparent;
    color: var(--banto-text-muted);
    font: inherit;
    cursor: pointer;
  }
  [role="tab"][aria-selected="true"] {
    color: var(--banto-primary);
    border-top-color: var(--banto-primary);
  }
  [role="tab"]:focus-visible {
    outline: 2px solid var(--banto-primary);
    outline-offset: -3px;
  }
  .description {
    flex-shrink: 0;
    margin: 0;
    min-height: 2.6em;
    padding: 6px 10px 22px;
    border-top: 1px solid var(--banto-border);
    font-size: 0.85rem;
  }
  .description-label {
    font-weight: 600;
    margin-right: 0.75em;
  }
  .panel-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  .actions {
    flex-shrink: 0;
    display: flex;
    justify-content: flex-end;
    padding: 8px 28px 8px 8px;
    border-top: 1px solid var(--banto-border);
  }
</style>
