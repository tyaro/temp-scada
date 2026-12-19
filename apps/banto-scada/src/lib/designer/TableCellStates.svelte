<script lang="ts">
  import type { Project, TableShape } from "../project";
  import { clearTableGridCell } from "../table";
  import BoolDisplayFields from "./BoolDisplayFields.svelte";
  import {
    OPTIONAL_TABLE_CELL_KEYS,
    TABLE_CELL_STATES_FIELD,
    readTableCellStateDraft,
    tableCellStateCandidates,
    tableCellStateField,
  } from "./forms/table-cell-states";
  // Issue #303 第2段: 表のフォーム（data-editor-form="object"）の中に置く。
  // 全セルの値は hidden の入力 1 つ（JSON）に持ち、下書き（drafts.track）は
  // それを保つ。実の欄は選んだセルの分だけ作り、囲むフォームには属させない
  // （存在しないフォームの form 属性）。欄の変更で JSON を書き換えて input を
  // 出し、JSON が外から変わったら（適用・取り消し・別の配置）欄へ写す。
  let {
    shape,
    definition,
    equipment,
    translationLocale,
  }: {
    shape: TableShape;
    translationLocale: "ja" | "en";
    definition: boolean;
    /** 画面の表のセルに割り当てる機器の台帳と種別（#312 W3a）。 */
    equipment?: Pick<Project, "equipment" | "equipmentTypes">;
  } = $props();
  const DETACHED = "table-cell-state-picker";
  const candidates = $derived(
    tableCellStateCandidates(
      shape,
      definition,
      (id) => equipment?.equipment?.find((item) => item.id === id)?.code,
    ),
  );
  let picked = $state("");
  const key = (cell: { row: number; column: number }) =>
    `${cell.row}:${cell.column}`;
  // 既定は値の出どころ（タグ・slot・機器の slot）のある最初のセル。
  const current = $derived(
    candidates.find((cell) => key(cell) === picked) ??
      candidates.find(({ row, column }) => {
        const cell = shape.cells[row]?.[column];
        return cell?.binding || cell?.slotBinding || cell?.equipmentSlot;
      }) ??
      candidates[0],
  );
  let store = $state<HTMLInputElement>();
  let editor = $state<HTMLDivElement>();
  let draft = $state.raw<Record<string, string>>({});
  /** 下書きに無くてもよい欄（無いときは空として写し、空にしたら項目を消す）。 */
  function isOptional(name: string) {
    return OPTIONAL_TABLE_CELL_KEYS.some((key) => name.endsWith(`:${key}`));
  }
  const field = (key: string) =>
    current ? tableCellStateField(current.row, current.column, key) : "";
  /** 選んだセルの機器（下書き）と、その種別の slot。 */
  const pickedEquipmentId = $derived(draft[field("equipmentId")] ?? "");
  const pickedSlots = $derived(
    equipment?.equipmentTypes?.find(
      (type) =>
        type.id ===
        equipment?.equipment?.find((item) => item.id === pickedEquipmentId)
          ?.typeId,
    )?.slots ?? [],
  );

  function load() {
    if (store) draft = readTableCellStateDraft(store.value);
  }
  // hidden の入力の value は value 属性を映すので、drafts の書き込み（update・
  // restore）を属性の変化で拾う。
  $effect(() => {
    if (!store) return;
    load();
    const observer = new MutationObserver(load);
    observer.observe(store, { attributes: true, attributeFilter: ["value"] });
    return () => observer.disconnect();
  });
  // 下書きを見える欄へ写す（選んだセルが変わったときも）。
  $effect(() => {
    const values = draft;
    void current;
    if (!editor) return;
    for (const control of editor.querySelectorAll<
      HTMLInputElement | HTMLSelectElement
    >("input[name], select[name]")) {
      const value =
        values[control.name] ?? (isOptional(control.name) ? "" : undefined);
      if (value === undefined) continue;
      if (control instanceof HTMLInputElement && control.type === "checkbox")
        control.checked = value === control.getAttribute("value");
      else if (control.value !== value) control.value = value;
    }
  });

  /** 見える欄の変更を JSON へ書き、フォームの下書きへ知らせる。 */
  function edit(event: Event) {
    const control = event.target;
    if (
      !store ||
      !(
        control instanceof HTMLInputElement ||
        control instanceof HTMLSelectElement
      ) ||
      !(control.name in draft || isOptional(control.name))
    )
      return;
    const value =
      control instanceof HTMLInputElement && control.type === "checkbox"
        ? control.checked
          ? control.value
          : ""
        : control.value;
    if ((draft[control.name] ?? "") === value && control.name in draft) return;
    const next = { ...draft, [control.name]: value };
    if (control.name === field("equipmentId")) equipmentChanged(next, value);
    // 書く先（機器・slot の組）が替わったら押下の指定を外し、付け直してもらう
    // （表示先を替えただけで別の機器・slot が書込みの対象にならないように、#471 レビュー）。
    if (
      control.name === field("equipmentId") ||
      control.name === field("slotName")
    )
      next[field("press")] = "";
    // 機器の slot の欄は空なら項目を消す（触らないセルと同じ下書きに戻す）。
    for (const name of Object.keys(next))
      if (isOptional(name) && next[name] === "") delete next[name];
    if (JSON.stringify(next) === JSON.stringify(draft)) return;
    draft = next;
    store.value = JSON.stringify(draft);
    store.dispatchEvent(new Event("input", { bubbles: true }));
  }

  /**
   * 機器を選び直したら、その種別に無い slot を替え、機器を外したら slot を消す。
   * 機器を選んだら同じセルのタグを下書きから消す（同時に持てない、#312 W3a）。
   */
  function equipmentChanged(next: Record<string, string>, id: string) {
    if (!current) return;
    const slots =
      equipment?.equipmentTypes?.find(
        (type) =>
          type.id ===
          equipment?.equipment?.find((item) => item.id === id)?.typeId,
      )?.slots ?? [];
    if (!slots.some((slot) => slot.name === next[field("slotName")]))
      next[field("slotName")] = slots[0]?.name ?? "";
    if (!id) {
      next[field("slotName")] = "";
      return;
    }
    const area = store?.form?.elements.namedItem("tableTags");
    if (!(area instanceof HTMLTextAreaElement)) return;
    const cleared = clearTableGridCell(area.value, current.row, current.column);
    if (cleared === area.value) return;
    area.value = cleared;
    area.dispatchEvent(new Event("input", { bubbles: true }));
  }

  /** bool の表示を使うにしたら、同じセルの書式を下書きから消す（同時に持てない）。 */
  function clearFormat(
    event: Event & { currentTarget: HTMLSelectElement },
    row: number,
    column: number,
  ) {
    if (event.currentTarget.value !== "enabled") return;
    const area = store?.form?.elements.namedItem("tableFormats");
    if (!(area instanceof HTMLTextAreaElement)) return;
    const next = clearTableGridCell(area.value, row, column);
    if (next === area.value) return;
    area.value = next;
    area.dispatchEvent(new Event("input", { bubbles: true }));
  }
</script>

<input type="hidden" name={TABLE_CELL_STATES_FIELD} bind:this={store} />
{#if current}
  <section class="cell-states" aria-label="セルの状態表示">
    <h3>セルの状態表示</h3>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">セル</span
      ><!-- 選択はフォームの値ではない（下書きにしない）ので、存在しないフォームに属させる。 --><select
        class="banto-field-control"
        form={DETACHED}
        aria-label="状態表示のセル"
        value={key(current)}
        onchange={(event) => (picked = event.currentTarget.value)}
      >
        {#each candidates as cell (key(cell))}
          <option value={key(cell)}>{cell.label}</option>
        {/each}
      </select></label
    >
    <div
      class="cell"
      bind:this={editor}
      data-table-cell-state-editor={key(current)}
      oninput={edit}
      onchange={edit}
    >
      {#if !definition && equipment}
        <!-- 画面の表のセルの値の出どころ: 機器の slot（#312 W3a。タグと排他）。 -->
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">機器</span><select
            class="banto-field-control"
            form={DETACHED}
            name={field("equipmentId")}
            aria-label="セルの機器"
            ><option value="">なし（タグか固定の文字）</option>
            {#each equipment.equipment ?? [] as item (item.id)}
              <option value={item.id}>{item.code} {item.name}</option>
            {/each}</select
          ></label
        >
        {#if pickedEquipmentId}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">slot</span><select
              class="banto-field-control"
              form={DETACHED}
              name={field("slotName")}
              aria-label="セルの機器のslot"
            >
              {#each pickedSlots as slot (slot.name)}
                <option value={slot.name}>{slot.label ?? slot.name}</option>
              {/each}</select
            ></label
          >
          <label class="press-check"
            ><input
              type="checkbox"
              form={DETACHED}
              name={field("press")}
              value="write"
              aria-label="押すとその場で書く（セル）"
            /><span>押すとその場で書く</span></label
          >
        {/if}
      {/if}
      {#if !definition && field("boolDisplayMode") in draft}
        <BoolDisplayFields
          {translationLocale}
          form={DETACHED}
          name={(field) =>
            tableCellStateField(current.row, current.column, field)}
          onmodechange={(event) =>
            clearFormat(event, current.row, current.column)}
        />
      {/if}
      {#if definition}
        <label class="press-check"
          ><input
            type="checkbox"
            form={DETACHED}
            name={tableCellStateField(current.row, current.column, "press")}
            value="write"
            aria-label="押すとその場で書く（セル）"
          /><span>押すとその場で書く</span></label
        >
      {/if}
      {#if field("stateTarget") in draft}
        <label class="banto-field banto-field--stacked target"
          ><span class="banto-field-label">状態の色の使い先</span><select
            class="banto-field-control"
            form={DETACHED}
            name={tableCellStateField(
              current.row,
              current.column,
              "stateTarget",
            )}
            aria-label="状態の色の使い先"
            ><option value="text">文字</option><option value="fill">塗り</option
            ></select
          ></label
        >
      {/if}
    </div>
    <p>
      {#if definition}
        状態の色の使い先は、セルの取得不能の色を書いたセルでだけ効きます（ないセルでは適用で外します）。
      {:else}
        bool
        の表示を使うにすると、そのセルの書式を消します（同時に持てません）。状態の色の使い先は
        bool の表示を使うセルでだけ効きます。セルのタグを外すと、同じ適用で bool
        の表示も外します。機器を選ぶと、そのセルのタグを消します（機器の slot
        の値を表示します）。
      {/if}
      「変更を適用」でほかの欄と一緒に確定します。
    </p>
  </section>
{/if}

<style>
  .cell-states {
    display: grid;
    gap: 8px;
  }
  h3 {
    font-size: 13px;
    font-weight: 600;
    margin: 0;
  }
  .press-check {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .press-check input {
    width: auto;
  }
  .target {
    margin-top: 8px;
  }
  p {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
  }
</style>
