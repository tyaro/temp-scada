<script lang="ts">
  import { tick } from "svelte";
  import type { ScreenObject, SymbolDefinition } from "../project";
  import {
    NEW_TEXT_ARGUMENT,
    suggestTextArgumentName,
  } from "./forms/text-argument";
  // 「新しく作る」を選んだときだけ出す、宣言の名前の欄（#345 A3）。欄は draft の基準値と
  // 照らせるように常に置き、選んでいない間は隠して空にする。
  let {
    object,
    definition,
    selectName,
    textName,
  }: {
    object: ScreenObject;
    definition: SymbolDefinition;
    /** 宣言を選ぶ欄と、文言の欄の name。 */
    selectName: string;
    textName: string;
  } = $props();
  let input = $state<HTMLInputElement>();
  let shown = $state(false);
  let composing = false;
  /** 変換を確定する Enter で、フォームを適用しない。 */
  function inputKey(event: KeyboardEvent) {
    if (
      event.key === "Enter" &&
      (composing || event.isComposing || event.keyCode === 229)
    )
      event.preventDefault();
  }
  const field = (name: string) => {
    const element = input?.form?.elements.namedItem(name);
    return element instanceof HTMLSelectElement ||
      element instanceof HTMLTextAreaElement
      ? element.value
      : "";
  };
  function read() {
    if (!input) return;
    const next = field(selectName) === NEW_TEXT_ARGUMENT;
    if (next === shown) return;
    shown = next;
    const value = next
      ? suggestTextArgumentName(
          definition.textArguments?.map(({ name }) => name) ?? [],
          field(textName),
        )
      : "";
    if (input.value === value) return;
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  $effect(() => {
    const form = input?.form;
    for (const type of ["change", "reset"]) form?.addEventListener(type, read);
    return () => {
      for (const type of ["change", "reset"])
        form?.removeEventListener(type, read);
    };
  });
  // 適用・元に戻すでは欄が基準値へ替わるだけで、イベントが来ない。
  $effect(() => {
    void object;
    void definition;
    void tick().then(read);
  });
</script>

<label class="banto-field banto-field--stacked" hidden={!shown}
  ><span class="banto-field-label">新しい「配置ごとの文言」の名前</span><input
    class="banto-field-control"
    name="textArgumentName"
    aria-label="新しい「配置ごとの文言」の名前"
    maxlength="80"
    bind:this={input}
    onkeydown={inputKey}
    oncompositionstart={() => (composing = true)}
    oncompositionend={() => (composing = false)}
  /></label
>

<style>
  label {
    grid-column: 1 / -1;
  }
  label[hidden] {
    display: none;
  }
</style>
