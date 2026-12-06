<script lang="ts">
  import type { Project, TableShape } from "../project";
  import { tableActionOverflows } from "../table";
  import {
    MAX_TABLE_ACTIONS,
    MAX_TABLE_ACTION_BUTTONS,
    MAX_TABLE_ACTION_LABEL,
    TABLE_BATCH_FIELD,
    readTableBatchDraft,
    tableBatchColumnOptions,
    tableBatchSlotOptions,
    type TableBatchDraft,
  } from "./forms/table-batch";
  // #312 W4b（screen-write-entry §6）: 画面直下の表のフォーム
  // （data-editor-form="object"）の中に置く。選択の列と一括のボタンは hidden の
  // 入力 1 つ（JSON）に持ち、下書き（drafts.track）はそれを保つ。見える欄は
  // 存在しないフォームに属させ、変更で JSON を書き換えて input を出す。
  let {
    shape,
    width,
    equipment,
  }: {
    shape: TableShape;
    /** 保存済みの表の幅（欄が読めないときの値）。 */
    width: number;
    /** slot の候補を作る機器の台帳と種別。 */
    equipment?: Pick<Project, "equipment" | "equipmentTypes">;
  } = $props();
  const DETACHED = "table-batch-detached";
  const columns = $derived(tableBatchColumnOptions(shape));
  const slots = $derived(tableBatchSlotOptions(shape, equipment));
  let store = $state<HTMLInputElement>();
  let draft = $state.raw<TableBatchDraft>({ column: "", actions: [] });

  // 下書きの表の幅・文字サイズ（フォームの欄から読む。幅の警告用）。
  let size = $state({ width: NaN, fontSize: NaN });

  function load() {
    if (!store) return;
    draft = readTableBatchDraft(store.value);
    readSize();
  }

  function readSize() {
    const form = store?.form;
    const read = (name: string, fallback: number) => {
      const value = (form?.elements.namedItem(name) as HTMLInputElement | null)
        ?.value;
      const number = Number(value);
      return value?.trim() && Number.isFinite(number) ? number : fallback;
    };
    size = {
      width: read("width", width),
      fontSize: read("tableFontSize", shape.style.fontSize),
    };
  }
  // hidden の入力の value は value 属性を映すので、drafts の書き込み（update・
  // restore）を属性の変化で拾う。
  $effect(() => {
    if (!store) return;
    load();
    const observer = new MutationObserver(load);
    observer.observe(store, { attributes: true, attributeFilter: ["value"] });
    const form = store.form;
    form?.addEventListener("input", readSize);
    form?.addEventListener("reset", readSize);
    return () => {
      observer.disconnect();
      form?.removeEventListener("input", readSize);
      form?.removeEventListener("reset", readSize);
    };
  });
  const overflows = $derived(
    draft.column === ""
      ? []
      : tableActionOverflows(
          draft.actions.map((action) => action.label.trim()),
          size.width,
          size.fontSize,
        ),
  );

  function commit(next: TableBatchDraft) {
    if (!store || JSON.stringify(next) === JSON.stringify(draft)) return;
    draft = next;
    store.value = JSON.stringify(next);
    store.dispatchEvent(new Event("input", { bubbles: true }));
  }

  /** 列を付けたとき一括のボタンが無ければ、候補の最初の slot で 1 つ足す。 */
  function setColumn(column: string) {
    commit({
      column,
      actions:
        column && !draft.actions.length && slots.length
          ? [defaultAction()]
          : draft.actions,
    });
  }

  function defaultAction() {
    const slot = slots[0];
    return {
      label: slot?.buttons[0]?.slice(0, MAX_TABLE_ACTION_LABEL) ?? "",
      slotName: slot?.slotName ?? "",
      buttonIndex: "0",
    };
  }

  function editAction(
    index: number,
    key: keyof TableBatchDraft["actions"][number],
    value: string,
  ) {
    const actions = draft.actions.map((action, at) =>
      at === index ? { ...action, [key]: value } : action,
    );
    commit({ ...draft, actions });
  }

  function addAction() {
    if (draft.actions.length >= MAX_TABLE_ACTIONS) return;
    commit({ ...draft, actions: [...draft.actions, defaultAction()] });
  }

  function removeAction(index: number) {
    commit({
      ...draft,
      actions: draft.actions.filter((_, at) => at !== index),
    });
  }

  /** 保存済みで候補に無い slot も選択肢に残す（種別との照合は host、W4a）。 */
  function slotChoices(slotName: string) {
    return slotName && !slots.some((slot) => slot.slotName === slotName)
      ? [
          ...slots,
          { slotName, label: `${slotName}（候補にありません）`, buttons: [] },
        ]
      : slots;
  }

  function buttonChoices(slotName: string, buttonIndex: string) {
    const labels =
      slots.find((slot) => slot.slotName === slotName)?.buttons ?? [];
    const count = Math.max(
      labels.length,
      Math.min(Number(buttonIndex) + 1, MAX_TABLE_ACTION_BUTTONS),
    );
    return Array.from({ length: count }, (_, index) => ({
      value: String(index),
      label: `${index + 1}: ${labels[index] ?? "（候補にありません）"}`,
    }));
  }
</script>

<input type="hidden" name={TABLE_BATCH_FIELD} bind:this={store} />
<section class="batch" aria-label="行を選んで一括">
  <h3>行を選んで一括</h3>
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">行を選ぶ列</span><select
      class="banto-field-control"
      form={DETACHED}
      aria-label="行を選ぶ列"
      value={draft.column}
      onchange={(event) => setColumn(event.currentTarget.value)}
      ><option value="">なし</option>
      {#each columns as option (option.column)}
        <option value={String(option.column)} disabled={!!option.reason}
          >{option.label}{option.reason ? `（${option.reason}）` : ""}</option
        >
      {/each}</select
    ></label
  >
  {#if draft.column !== ""}
    {#each draft.actions as action, index (index)}
      <fieldset class="action" aria-label={`一括のボタン${index + 1}`}>
        <legend>一括のボタン{index + 1}</legend>
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">見出し</span><input
            class="banto-field-control"
            form={DETACHED}
            aria-label={`一括のボタン${index + 1}の見出し`}
            maxlength={MAX_TABLE_ACTION_LABEL}
            value={action.label}
            oninput={(event) =>
              editAction(index, "label", event.currentTarget.value)}
          /></label
        >
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">slot</span><select
            class="banto-field-control"
            form={DETACHED}
            aria-label={`一括のボタン${index + 1}のslot`}
            value={action.slotName}
            onchange={(event) =>
              editAction(index, "slotName", event.currentTarget.value)}
          >
            {#if !action.slotName}<option value="">選択してください</option
              >{/if}
            {#each slotChoices(action.slotName) as slot (slot.slotName)}
              <option value={slot.slotName}>{slot.label}</option>
            {/each}</select
          ></label
        >
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">書くボタン</span><select
            class="banto-field-control"
            form={DETACHED}
            aria-label={`一括のボタン${index + 1}の書くボタン`}
            value={action.buttonIndex}
            onchange={(event) =>
              editAction(index, "buttonIndex", event.currentTarget.value)}
          >
            {#each buttonChoices(action.slotName, action.buttonIndex) as choice (choice.value)}
              <option value={choice.value}>{choice.label}</option>
            {/each}</select
          ></label
        >
        <button type="button" onclick={() => removeAction(index)}
          >一括のボタン{index + 1}を外す</button
        >
      </fieldset>
    {/each}
    <button
      type="button"
      disabled={draft.actions.length >= MAX_TABLE_ACTIONS}
      onclick={addAction}>一括のボタンを足す</button
    >
  {/if}
  {#if overflows.length}
    <p class="warning" role="status" data-table-action-overflow>
      表の幅が足りず、ボタンの見出しが切れます: {draft.actions[overflows[0]]
        .label}{overflows.length > 1
        ? " ほか"
        : ""}。表を広げるか、ボタンを減らすか、見出しを短くしてください。
    </p>
  {/if}
  <p>
    行を選ぶ列は、値（タグ・slot）を持たず、機器のslotのセルのある行では文字も空の列だけ選べます。チェックは機器のslotのセルのある行にだけ描きます。一括のボタン（{MAX_TABLE_ACTIONS}個まで）は表の配置の下端に並び、表の行はその上に詰めます。slotの候補は、表の機器の種別のうち操作のボタンを持つslotです。押したときの動きは今後の版で付けます。「変更を適用」でほかの欄と一緒に確定します。
  </p>
</section>

<style>
  .batch {
    display: grid;
    gap: 8px;
  }
  h3 {
    font-size: 13px;
    font-weight: 600;
    margin: 0;
  }
  .action {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  legend {
    font-size: 12px;
    padding: 0 4px;
  }
  .warning {
    color: var(--banto-danger, #b3261e);
  }
  p {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
  }
</style>
