<script lang="ts">
  import { tick } from "svelte";
  import { getTemplateRowContext, templateFieldResult } from "./template-row";
  // 直前の兄弟要素の入力欄を読み、表示中の行で置き換えた結果を出す（#536 T1c）。
  // 欄は未適用の文字を DOM に持つので、フォームのイベントで読み直す。
  let {
    locale,
  }: {
    /** 訳の欄なら、その言語。 */
    locale?: string;
  } = $props();
  const context = getTemplateRowContext();
  let root = $state<HTMLParagraphElement>();
  let text = $state("");
  const field = () =>
    root?.previousElementSibling?.querySelector<
      HTMLInputElement | HTMLTextAreaElement
    >("input, textarea");
  const read = () => (text = field()?.value ?? "");
  $effect(() => {
    if (!context?.template) return;
    const form = field()?.form;
    const later = () => void tick().then(read);
    for (const type of ["input", "change", "reset"])
      form?.addEventListener(type, later);
    return () => {
      for (const type of ["input", "change", "reset"])
        form?.removeEventListener(type, later);
    };
  });
  $effect(() => {
    void context?.key;
    if (context?.template) void tick().then(read);
  });
  const result = $derived(
    templateFieldResult(text, context?.template, context?.row, locale),
  );
</script>

<p
  class="full-width"
  class:error={!!result && "error" in result}
  data-template-result
  hidden={!result}
  bind:this={root}
>
  {#if result}{"error" in result
      ? result.error
      : `この行では: ${result.text || "（空）"}`}{/if}
</p>

<style>
  p {
    margin: 2px 0 6px;
    font-size: 11px;
    color: var(--banto-text-muted);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  p[hidden] {
    display: none;
  }
  .error {
    color: var(--banto-danger);
  }
</style>
