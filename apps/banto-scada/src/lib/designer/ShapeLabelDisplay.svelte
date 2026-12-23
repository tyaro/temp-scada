<script lang="ts">
  import TemplateResult from "./TemplateResult.svelte";
  import { tick } from "svelte";
  import { isAreaShape, type ScreenObject } from "../project";
  import type { createDraftGuard } from "./drafts.svelte";
  import BoolDisplayFields from "./BoolDisplayFields.svelte";
  import StateDisplayFields from "./StateDisplayFields.svelte";
  import {
    boolUnknownColorProblem,
    labelContrastNotes,
    readLabelDisplay,
    SHAPE_LABEL_DISPLAY_MODES,
    shapeBindingName,
    shapeLabelDisplayValues,
    type LabelContrastNote,
  } from "./forms/shape-label-display";
  // 図形の中の文字の「文字の状態表示」（#598 S4）。タグ（図形と別にできる）と、真偽・状態の
  // どちらかの表示。適用で 1 履歴。欄は全部フォームに置いたまま、選んだものだけを見せる。
  let {
    translationLocale,
    object,
    background,
    targetKey,
    locked,
    catalogAvailable,
    catalogNotice,
    drafts,
    onsubmit,
    onpicktag,
  }: {
    translationLocale: "ja" | "en";
    object: ScreenObject;
    /** 画面（Symbol 定義）の背景色（コントラストの計算に使う）。 */
    background: string;
    targetKey: string;
    locked: boolean;
    catalogAvailable: boolean;
    catalogNotice: string;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
    /** 「タグを選択」の窓を開く（真偽は bit、状態は数値のタグ）。 */
    onpicktag: (input: HTMLInputElement, expected: "number" | "bool") => void;
  } = $props();
  let tagInput = $state<HTMLInputElement>();
  let formElement = $state<HTMLFormElement>();
  const values = $derived(shapeLabelDisplayValues(object, translationLocale));
  const shapeBinding = $derived(shapeBindingName(object));
  const area = $derived(isAreaShape(object.shape) ? object.shape : undefined);
  const saved = $derived(area?.label);
  /** 見本の元（欄の今の値。読めない間は undefined）と、取得不能の色の警告。 */
  let notes = $state.raw<LabelContrastNote[]>([]);
  let sameColor = $state<string | undefined>();
  let mode = $state("none");
  function preview() {
    const form = formElement;
    if (!form) return;
    const data = new FormData(form);
    mode = String(data.get("displayMode") ?? "none");
    const display = readLabelDisplay(data, saved?.boolDisplay);
    notes = display ? labelContrastNotes(object, display, background) : [];
    sameColor =
      display && "bool" in display
        ? boolUnknownColorProblem(display.bool)
        : undefined;
  }
  $effect(() => {
    // 確定値が変わったら、`drafts.track` が欄を書き換えた後に読み直す（未適用の欄は保たれる）。
    void values;
    void object.opacity;
    void tick().then(preview);
  });
  function sameTag() {
    if (!tagInput || !shapeBinding) return;
    tagInput.value = shapeBinding;
    tagInput.dispatchEvent(new Event("input", { bubbles: true }));
  }
  function pick() {
    if (!tagInput) return;
    onpicktag(tagInput, mode === "state" ? "number" : "bool");
  }
  const lows = $derived(notes.filter((note) => note.low));
  /** 注記に並べる組（多いときは先頭だけ）。 */
  const lowList = $derived(
    lows
      .slice(0, 12)
      .map((note) => `${note.row}／${note.fill}`)
      .join("、") + (lows.length > 12 ? `、ほか${lows.length - 12}組` : ""),
  );
</script>

<form
  use:drafts.track={values}
  data-editor-form="shape-label-display"
  data-draft-order="last"
  data-object-id={object.id}
  data-target-key={targetKey}
  aria-label="図形の文字の状態表示"
  bind:this={formElement}
  oninput={preview}
  onchange={preview}
  onreset={() => void tick().then(preview)}
  {onsubmit}
>
  <fieldset disabled={locked}>
    <legend>文字の状態表示</legend>
    <div class="tag-binding">
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">タグ（外部名）</span><input
          class="banto-field-control"
          bind:this={tagInput}
          name="externalName"
          data-explicit-apply
          aria-label="文字の状態表示のタグ（外部名）"
          maxlength="1024"
          placeholder="PLC01.Step.Heat"
        /></label
      >
      <button
        type="button"
        aria-label="文字の状態表示のタグを選択"
        title="候補からタグを選択"
        disabled={!catalogAvailable}
        onclick={pick}>…</button
      >
    </div>
    <TemplateResult />
    <p class="note">{catalogNotice}</p>
    <button
      type="button"
      class="same-tag"
      disabled={!shapeBinding}
      onclick={sameTag}>図形と同じタグ</button
    >
    {#if !shapeBinding}<p class="note" role="note" data-same-tag-reason>
        図形にタグがありません。「タグの色」でタグを設定すると、ここへ写せます。
      </p>{/if}
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">表示</span><select
        class="banto-field-control"
        name="displayMode"
        aria-label="文字の表示の種類"
        >{#each SHAPE_LABEL_DISPLAY_MODES as item (item.value)}<option
            value={item.value}>{item.label}</option
          >{/each}</select
      ></label
    >
    <div class="mode bool" role="group" aria-label="文字の真偽の欄">
      <BoolDisplayFields {translationLocale} mode={false} />
      <p>
        bit タグがGoodのときだけ true / false
        の文字と色を表示します。未接続・不良・更新停止・数値タグなどは理由の文字と取得不能の色にします。
      </p>
      {#if sameColor}<p class="error" role="alert" data-label-display-error>
          {sameColor}。このままでは適用できません。
        </p>{/if}
    </div>
    <div class="mode state" role="group" aria-label="文字の状態の欄">
      <StateDisplayFields {translationLocale} />
      <p>
        整数のタグがGoodのとき、当たった行の文字と色を表示します。どの行にも当たらないときは「該当なし」、未接続・不良・更新停止・整数でない値などは理由の文字と取得不能の色にします。
      </p>
    </div>
    {#if notes.length}
      <ul class="swatches" aria-label="文字色の見本">
        {#each notes as note, index (index)}
          <li data-contrast-low={note.low ? "" : undefined}>
            <span class="swatch" style:background-color={note.fillColor}
              ><span style:color={note.textColor}>文字</span></span
            >{note.row}／{note.fill}（{note.ratio.toFixed(1)}）
          </li>
        {/each}
      </ul>
      {#if lows.length}<p class="note" role="note" data-contrast-note>
          コントラスト比が4.5未満の組があります（{lowList}）。読みにくい場合は文字色か塗りの色を替えてください（適用はできます）。
        </p>{/if}
    {/if}
    <p>
      タグを空にするか「使わない」にして適用すると、タグと表示を外します。文言を空にして文字を消すと、表示も一緒に消えます。
    </p>
    <button type="submit">文字の状態表示を適用</button>
  </fieldset>
</form>

<style>
  form {
    margin-bottom: 16px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--banto-border);
  }
  fieldset {
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
    display: grid;
    gap: 8px;
  }
  legend {
    font-size: 13px;
    font-weight: 600;
    margin-bottom: 10px;
  }
  .mode {
    display: none;
  }
  form:has(option[value="bool"]:checked) .bool,
  form:has(option[value="state"]:checked) .state {
    display: block;
  }
  p {
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
    margin: 0;
  }
  p.error {
    color: var(--banto-danger, #dc2626);
  }
  .tag-binding {
    display: flex;
    align-items: flex-end;
    gap: 6px;
  }
  .tag-binding label {
    flex: 1;
    min-width: 0;
  }
  .tag-binding button {
    flex: 0 0 32px;
    height: 34px;
    padding: 0;
  }
  .same-tag {
    justify-self: start;
  }
  .swatches {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 4px;
    font-size: 12px;
  }
  .swatches li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .swatch {
    display: inline-grid;
    place-items: center;
    width: 48px;
    height: 22px;
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font-size: 12px;
  }
  button {
    padding: 7px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
  }
  button[type="submit"] {
    justify-self: start;
  }
  fieldset:disabled {
    opacity: 0.55;
  }
</style>
