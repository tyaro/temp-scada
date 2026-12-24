<script lang="ts">
  import TemplateResult from "./TemplateResult.svelte";
  import { isRearrangingBlur } from "./dock-focus";
  import TextArgumentName from "./TextArgumentName.svelte";
  import { NEW_TEXT_ARGUMENT, textArgumentChoice } from "./forms/text-argument";
  import {
    isAreaShape,
    type ScreenObject,
    type SymbolDefinition,
  } from "../project";
  import { shapeLabelFormValues } from "./forms/shape-label";
  import type { createDraftGuard } from "./drafts.svelte";
  let {
    object,
    definition,
    translationLanguage,
    background,
    targetKey,
    locked,
    drafts,
    onsubmit,
  }: {
    object: ScreenObject;
    /** 共有定義の編集中だけ。配置ごとの文言（#345）の宣言を選べる。 */
    definition?: SymbolDefinition;
    translationLanguage: string;
    background: string;
    targetKey: string;
    locked: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  // 面の図形の中の文字（#305 L2）。塗り・状態色と同じく独立した draft を持つ。
  const values = $derived(shapeLabelFormValues(object, background));
  const hasLabel = $derived(isAreaShape(object.shape) && !!object.shape.label);
  const stateLabel = $derived(
    isAreaShape(object.shape) && !!object.shape.label?.binding,
  );
  let composing = false;
  /** Text の文言の欄と同じ: Enter は改行、Ctrl／⌘＋Enter で確定。IME 変換中は確定しない。 */
  function textAreaKey(event: KeyboardEvent) {
    if (
      event.key !== "Enter" ||
      !(event.ctrlKey || event.metaKey) ||
      event.altKey
    )
      return;
    event.preventDefault();
    if (composing || event.isComposing || event.keyCode === 229) return;
    (event.currentTarget as HTMLTextAreaElement).form?.requestSubmit();
  }
  /** 数値の欄は既存の数値の欄と同じく blur でも確定する（文字がある間だけ。無い間は文言の確定で入る）。 */
  function blurSize(event: FocusEvent) {
    const input = event.currentTarget as HTMLInputElement;
    if (
      isRearrangingBlur(event) ||
      composing ||
      locked ||
      drafts.pending ||
      !hasLabel ||
      !input.isConnected ||
      input.value === values.labelFontSize
    )
      return;
    input.form?.requestSubmit();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (IME Enter guard on the whole label form) -->
<form
  use:drafts.track={values}
  data-editor-form="shape-label"
  data-draft-order="last"
  data-object-id={object.id}
  data-target-key={targetKey}
  aria-label="図形の文字"
  oncompositionstart={() => (composing = true)}
  oncompositionend={() => (composing = false)}
  onkeydown={(event) => {
    if (
      event.key === "Enter" &&
      (composing || event.isComposing || event.keyCode === 229)
    )
      event.preventDefault();
  }}
  onsubmit={(event) => {
    if (composing) event.preventDefault();
    else onsubmit(event);
  }}
>
  <h3>文字</h3>
  <fieldset disabled={locked}>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label"
        >{isAreaShape(object.shape) && object.shape.label?.textArgument
          ? "既定の文言"
          : "文言"}</span
      ><textarea
        class="banto-field-control"
        name="labelText"
        aria-label="図形の文言"
        aria-describedby="shape-label-help"
        rows="3"
        wrap="off"
        onkeydown={textAreaKey}></textarea></label
    >
    <TemplateResult />
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label"
        >図形の文言の訳（{translationLanguage}）</span
      ><textarea
        class="banto-field-control"
        name="translatedLabel"
        readonly={stateLabel}
        aria-describedby={stateLabel
          ? "shape-label-translation-note"
          : undefined}
        rows="3"
        maxlength="1000"
        onkeydown={textAreaKey}></textarea></label
    >
    <TemplateResult locale={translationLanguage === "日本語" ? "ja" : "en"} />
    {#if stateLabel}<p id="shape-label-translation-note">
        運転表示にはタグの状態文言を表示します。「文字の状態表示」で設定してください。静的な文言の訳は保持されます。
      </p>{/if}
    {#if definition}
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">文言の使い方</span><select
          class="banto-field-control"
          name="labelArgument"
          aria-label="図形の文言の使い方"
          ><option value="">すべての配置で同じ文言</option><optgroup
            label="配置ごとの文言"
            >{#each definition.textArguments ?? [] as argument (argument.id)}<option
                value={textArgumentChoice(argument.id)}>{argument.name}</option
              >{/each}<option value={NEW_TEXT_ARGUMENT}>新しく作る…</option
            ></optgroup
          ></select
        ></label
      >
      <TextArgumentName
        {object}
        {definition}
        selectName="labelArgument"
        textName="labelText"
      />
    {/if}
    <div class="options">
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">文字サイズ</span><input
          class="banto-field-control"
          name="labelFontSize"
          aria-label="図形の文字サイズ"
          type="text"
          inputmode="decimal"
          onblur={blurSize}
        /></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">文字の太さ</span><select
          class="banto-field-control"
          name="labelFontWeight"
          aria-label="図形の文字の太さ"
          ><option value="normal">標準</option><option value="bold">太字</option
          ></select
        ></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">文字揃え</span><select
          class="banto-field-control"
          name="labelAlign"
          aria-label="図形の文字揃え"
          ><option value="left">左</option><option value="center">中央</option
          ><option value="right">右</option></select
        ></label
      >
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">折返し</span><select
          class="banto-field-control"
          name="labelWrap"
          aria-label="図形の文字の折返し"
          ><option value="none">折返しなし</option><option value="word"
            >枠幅で折返し</option
          ></select
        ></label
      >
      <label
        >文字色<input
          name="labelColor"
          aria-label="図形の文字色"
          type="color"
          oninput={(event) => {
            const auto =
              event.currentTarget.form?.elements.namedItem("labelColorAuto");
            if (auto instanceof HTMLInputElement) auto.value = "";
          }}
        /></label
      ><input type="hidden" name="labelColorAuto" />
    </div>
    <p id="shape-label-help">
      Enter で改行、Ctrl／⌘＋Enter
      か「文字を適用」で確定します。文言を空にして確定すると文字を消します。{hasLabel
        ? ""
        : "書式は文言と一緒に入ります。"}
    </p>
    <button type="submit">文字を適用</button>
  </fieldset>
</form>

<style>
  form {
    margin-bottom: 16px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--banto-border);
  }
  h3 {
    font-size: 13px;
    margin: 0 0 10px;
  }
  fieldset {
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
    display: grid;
    gap: 8px;
  }
  .options {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }
  label {
    display: grid;
    gap: 5px;
    font-size: 12px;
  }
  textarea {
    resize: vertical;
    font: inherit;
  }
  p {
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
    margin: 0;
  }
  button {
    justify-self: start;
    padding: 7px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
  }
  fieldset:disabled {
    opacity: 0.55;
  }
</style>
