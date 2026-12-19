<script lang="ts">
  import { MAX_BOOL_LABEL_LENGTH } from "./forms/bool-display";
  // Text の「bool の表示」と表のセルの状態表示が共有する入力欄。値は呼び元の
  // フォームの下書き（drafts.track）が入れ、name は呼び元が決める。
  let {
    name = (key: string) => key,
    form,
    texts = true,
    translationLocale = "en",
    modeLabel = "bool の表示を使う",
    mode = true,
    onmodechange,
  }: {
    /** フォームの項目名（表のセルごとに別の名前にする）。 */
    name?: (key: string) => string;
    /** 欄の form 属性（表のセルの欄は囲むフォームに属させず、値を呼び元が出し入れする）。 */
    form?: string;
    /** true / false の文字の欄を出すか（図形のタグの色は色だけ。#343 B3）。 */
    texts?: boolean;
    translationLocale?: "en" | "ja";
    /** 「使用」の欄の読み上げ名。 */
    modeLabel?: string;
    /** 「使用」の欄を出すか（Text の「表示」の選択は呼び元が持つ。#598 D5）。 */
    mode?: boolean;
    onmodechange?: (
      event: Event & { currentTarget: HTMLSelectElement },
    ) => void;
  } = $props();
</script>

{#if mode}
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">使用</span><select
      class="banto-field-control"
      {form}
      name={name("boolDisplayMode")}
      aria-label={modeLabel}
      onchange={onmodechange}
      ><option value="disabled">使用しない</option><option value="enabled"
        >使用する</option
      ></select
    ></label
  >
{/if}
<div class="rows">
  {#if texts}
    <label
      >true の文字<input
        {form}
        name={name("trueText")}
        aria-label="true の文字"
        maxlength={MAX_BOOL_LABEL_LENGTH}
      /></label
    ><label
      >true の文字の訳（{translationLocale}）<input
        {form}
        name={name(`trueTranslation_${translationLocale}`)}
        maxlength={MAX_BOOL_LABEL_LENGTH}
      /></label
    >
  {/if}
  <label class:wide={!texts}
    >{texts ? "色" : "true の色"}<input
      type="color"
      {form}
      name={name("trueColor")}
      aria-label="true の色"
    /></label
  >
  <label
    >true の点滅<select
      class="true-blink"
      {form}
      name={name("trueBlink")}
      aria-label="true の点滅"
      ><option value="none">点滅しない</option><option value="fade"
        >色 ⇄ 薄く</option
      ><option value="color">色 ⇄ 2つめの色</option></select
    ></label
  >
  <label class="blink-color true-blink-color"
    >2つめの色<input
      type="color"
      {form}
      name={name("trueBlinkColor")}
      aria-label="true の点滅の2つめの色"
    /></label
  >
  {#if texts}
    <label
      >false の文字<input
        {form}
        name={name("falseText")}
        aria-label="false の文字"
        maxlength={MAX_BOOL_LABEL_LENGTH}
      /></label
    ><label
      >false の文字の訳（{translationLocale}）<input
        {form}
        name={name(`falseTranslation_${translationLocale}`)}
        maxlength={MAX_BOOL_LABEL_LENGTH}
      /></label
    >
  {/if}
  <label class:wide={!texts}
    >{texts ? "色" : "false の色"}<input
      type="color"
      {form}
      name={name("falseColor")}
      aria-label="false の色"
    /></label
  >
  <label
    >false の点滅<select
      class="false-blink"
      {form}
      name={name("falseBlink")}
      aria-label="false の点滅"
      ><option value="none">点滅しない</option><option value="fade"
        >色 ⇄ 薄く</option
      ><option value="color">色 ⇄ 2つめの色</option></select
    ></label
  >
  <label class="blink-color false-blink-color"
    >2つめの色<input
      type="color"
      {form}
      name={name("falseBlinkColor")}
      aria-label="false の点滅の2つめの色"
    /></label
  >
  <label class="wide"
    >取得不能の色<input
      type="color"
      {form}
      name={name("unknownColor")}
      aria-label="取得不能の色"
    /></label
  >
</div>

<style>
  .rows {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 1fr);
    gap: 8px;
    margin-top: 10px;
  }
  /* 2つめの色は「色 ⇄ 2つめの色」の行だけ出す（機器種別の編集と同じ。#310）。
     値は呼び元が欄へ直接入れるので、選択中の option で切り替える。隠しても
     場所は残し、欄の並びを崩さない。値は欄に残るので 2 色へ戻すと復元する。 */
  .blink-color {
    visibility: hidden;
  }
  .rows:has(.true-blink option[value="color"]:checked) .true-blink-color,
  .rows:has(.false-blink option[value="color"]:checked) .false-blink-color {
    visibility: visible;
  }
  .wide {
    grid-column: 1 / -1;
  }
  .rows label {
    display: grid;
    gap: 5px;
    font-size: 12px;
  }
  select,
  input {
    width: 100%;
    min-width: 0;
    padding: 7px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
  }
  input[type="color"] {
    height: 30px;
    padding: 2px;
  }
</style>
