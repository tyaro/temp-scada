<script lang="ts">
  import { untrack } from "svelte";
  import EquipmentOperationRows from "./EquipmentOperationRows.svelte";
  import EquipmentFaceplatePanel from "./EquipmentFaceplatePanel.svelte";
  import TuningTrend from "./TuningTrend.svelte";
  import type { LiveTrendHost } from "../history/live-trend-state.svelte";
  import { tuningTrendPens } from "../tuning-trend";
  import { equipmentFaceplatePanel } from "../faceplate-panel";
  import { operationRows } from "../operation";
  import type {
    OperationHost,
    OperationPlacement,
  } from "../operation-faceplate";
  import type { EquipmentContext } from "../symbol-slots";
  import type { Project } from "../project";
  import {
    equipmentTuningTable,
    type TuningRow,
    type TuningTab,
  } from "../tuning-table";

  /**
   * チューニングの窓の中身（instrument-faceplate §3、#311 F5a）。左に項目の表
   * （基本・全体のタブと選んだ行の説明）、右に小窓と同じ盤面と「閉じる」。
   * 中央はトレンドの列（F6a。`scale` を持つ slot が無い機器は出さない）。書ける数値の行は、データの欄から右の盤面と
   * 同じ経路（入力の検査・確認の小窓・実行記録）で書ける（F5b）。
   */
  let {
    equipmentId,
    project,
    equipmentContext,
    operations,
    placement = null,
    live,
    onfront,
    onclose,
  }: {
    equipmentId: string;
    project: Project;
    equipmentContext: EquipmentContext;
    /** 操作の host。あれば右の盤面は操作できる（引き継いだ配置で要求する）。 */
    operations?: OperationHost;
    /** 開いた小窓の配置。一覧から開いた小窓の「詳細」は無し（読むだけ）。 */
    placement?: OperationPlacement | null;
    /** 運転表示の常時表示の口。あればトレンドの記録のペンが過去を描く（F6b）。 */
    live?: LiveTrendHost;
    /** この窓を前面へ出す（トレンドの収集中一覧から）。 */
    onfront?: () => void;
    onclose: () => void;
  } = $props();
  const uid = $props.id();
  const table = $derived(equipmentTuningTable(equipmentId, equipmentContext));
  const trendPens = $derived(tuningTrendPens(equipmentId, equipmentContext));
  // ペンの組が変わらない間は同じ配列を渡し、トレンドの列を作り直さない。
  const trendKey = $derived(trendPens.map((pen) => pen.name).join("\u0000"));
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
    editing = undefined;
  }

  /** 右の盤面の操作の部品。セルからの書込みはこの部品の検査と確認を使う（F5b）。 */
  let operationPanel = $state<ReturnType<typeof EquipmentOperationRows>>();
  let tableEl = $state<HTMLTableElement>();
  /** 入力欄にしているデータの欄（行の名前）と、打っている値・検査の誤り。 */
  let editing = $state<string>();
  let draft = $state("");
  let draftError = $state<string>();
  /**
   * データの欄を入力欄にできるか（§3）。Good の値を持つ、右の盤面の操作の行が
   * 今押せる数値の行だけ。読むだけの窓（配置なし・操作の host なし）は書けない。
   */
  const editable = (row: TuningRow) =>
    !!operations &&
    !!placement &&
    row.state === "good" &&
    !!operationPanel?.canEditInput(row.name);
  // 配置が替わったら（同じ窓を別の配置や一覧から開き直したとき）、セルの下書きを
  // 持ち越さない。右の盤面の入力と同じ規則で、同じ配置からの前面化では保つ。
  const placementKey = $derived(
    placement ? `${placement.screenId}\u0000${placement.objectId}` : "",
  );
  $effect(() => {
    placementKey;
    untrack(() => {
      editing = undefined;
      draft = "";
      draftError = undefined;
    });
  });
  function startEdit(row: TuningRow) {
    chosenRow = row.name;
    if (editing === row.name || !editable(row)) return;
    editing = row.name;
    draft = row.value;
    draftError = undefined;
  }
  function stopEdit() {
    editing = undefined;
    draftError = undefined;
    tableEl?.focus();
  }
  function submitEdit(row: TuningRow) {
    if (!operationPanel) return;
    const error = operationPanel.submitInput(row.name, draft, tableEl ?? null);
    if (error) {
      draftError = error;
      return;
    }
    // 確認の小窓へ進んだ。開く前に焦点を表へ移し、閉じたら表へ戻るようにする。
    stopEdit();
  }
  function editKey(event: KeyboardEvent) {
    // 表の行の移動や窓の Esc へ渡さない。
    event.stopPropagation();
    if (event.key === "Escape" && !event.isComposing) {
      event.preventDefault();
      stopEdit();
    }
  }
  function focusInput(node: HTMLInputElement) {
    node.focus();
    node.select();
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
    if (event.target !== event.currentTarget) return;
    if (
      (event.key === "Enter" || event.key === "F2") &&
      selected &&
      !event.isComposing
    ) {
      event.preventDefault();
      startEdit(selected);
      return;
    }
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

<div class="tuning" class:with-trend={trendPens.length > 0}>
  <section class="items" aria-label="項目の表">
    <div class="table-scroll">
      <table
        role="grid"
        tabindex="0"
        aria-label={`項目の表：${tab === "basic" ? "基本" : "全体"}`}
        aria-activedescendant={selected
          ? `${uid}-row-${selected.no}`
          : undefined}
        bind:this={tableEl}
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
            {@const canEdit = editable(row)}
            <tr
              id={`${uid}-row-${row.no}`}
              data-tuning-row={row.name}
              aria-selected={row === selected}
              onclick={() => {
                if (editing !== row.name) editing = undefined;
                chosenRow = row.name;
              }}
            >
              <td class="no">{row.no}</td>
              <td>{row.label}</td>
              <td
                class="value"
                class:unavailable={row.state !== "good"}
                class:editable={canEdit}
                aria-readonly={canEdit ? "false" : "true"}
                title={canEdit ? "押すか Enter で値を入れる" : undefined}
                data-tuning-value
                data-tuning-editable={canEdit ? "" : undefined}
                onclick={() => startEdit(row)}
              >
                {#if editing === row.name && canEdit}
                  <form
                    class="cell-edit"
                    onsubmit={(event) => {
                      event.preventDefault();
                      submitEdit(row);
                    }}
                  >
                    <input
                      type="text"
                      inputmode="decimal"
                      aria-label={`${row.label}の値`}
                      aria-invalid={draftError ? "true" : undefined}
                      bind:value={draft}
                      oninput={() => (draftError = undefined)}
                      onkeydown={editKey}
                      use:focusInput
                    /><button type="submit">設定</button>
                  </form>
                  {#if draftError}<p
                      class="cell-error"
                      role="alert"
                      data-tuning-error
                    >
                      {draftError}
                    </p>{/if}
                {:else}{row.value}{/if}
              </td>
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
  {#if trendPens.length}
    {#key trendKey}
      <TuningTrend
        {equipmentId}
        {equipmentContext}
        pens={trendPens}
        {live}
        {onfront}
      />
    {/key}
  {/if}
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
          bind:this={operationPanel}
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
    /* 窓を列の最小幅より狭くしても、右の盤面と操作へ横のスクロールで届く。 */
    overflow-x: auto;
  }
  .tuning.with-trend {
    grid-template-columns:
      minmax(220px, 0.8fr) minmax(320px, 1.6fr)
      minmax(240px, 300px);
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
  /* 書けるデータの欄は入力欄に似せた枠で示す（書けない欄は今の表示のまま）。 */
  .value.editable {
    cursor: text;
    box-shadow: inset 0 0 0 1px var(--banto-border);
    background: var(--banto-surface);
  }
  .cell-edit {
    display: flex;
    gap: 4px;
    justify-content: flex-end;
  }
  .cell-edit input {
    width: 7em;
    min-width: 0;
    text-align: right;
    font: inherit;
  }
  .cell-error {
    margin: 2px 0 0;
    color: var(--banto-danger, var(--banto-text));
    white-space: normal;
    text-align: left;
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
