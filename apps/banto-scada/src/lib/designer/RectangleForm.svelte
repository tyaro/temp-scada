<script lang="ts">
  import type { ScreenObject } from "../project";
  import type { createDraftGuard } from "./drafts.svelte";
  import { rectangleFormValues } from "./forms/rectangle-form";
  // 矩形の形（#344）: 角のある矩形・角丸（端子）・両脇の縦線（定義済みの処理の箱）。
  let {
    object,
    targetKey,
    locked,
    drafts,
    onsubmit,
  }: {
    object: ScreenObject;
    targetKey: string;
    locked: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  const values = $derived(rectangleFormValues(object));
  const strokeless = $derived(
    object.shape.type === "rectangle" && !object.shape.paint.stroke,
  );
  let kind = $state("none");
  let form: HTMLFormElement;
  let composing = false;
  function sync() {
    const select = form.elements.namedItem("rectangleForm");
    if (select instanceof HTMLSelectElement) kind = select.value;
  }
  function track(node: HTMLFormElement, next: Record<string, string>) {
    form = node;
    const tracked = drafts.track(node, next);
    sync();
    return {
      update(value: Record<string, string>) {
        tracked.update(value);
        sync();
      },
      destroy: () => tracked.destroy(),
    };
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (IME Enter guard on the whole form) -->
<form
  use:track={values}
  data-editor-form="rectangle-form"
  data-object-id={object.id}
  data-target-key={targetKey}
  aria-label="矩形の形"
  onreset={() => queueMicrotask(sync)}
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
  <h3>矩形の形</h3>
  <fieldset disabled={locked}>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">形</span><select
        class="banto-field-control"
        name="rectangleForm"
        aria-label="矩形の形"
        onchange={sync}
        ><option value="none">角のある矩形</option><option value="rounded"
          >角丸（端子）</option
        ><option value="sideLines">両脇に縦線</option></select
      ></label
    >
    <label class="banto-field banto-field--stacked" hidden={kind !== "rounded"}
      ><span class="banto-field-label">角の丸み（短い辺に対する %）</span><input
        class="banto-field-control"
        name="cornerRatio"
        aria-label="角の丸み（%）"
        type="text"
        inputmode="decimal"
        disabled={kind !== "rounded"}
      /></label
    >
    <label
      class="banto-field banto-field--stacked"
      hidden={kind !== "sideLines"}
      ><span class="banto-field-label">縦線の位置（左右の端から）</span><input
        class="banto-field-control"
        name="sideLineInset"
        aria-label="縦線の位置"
        type="text"
        inputmode="decimal"
        disabled={kind !== "sideLines"}
      /></label
    >
    {#if kind === "rounded"}<p>50 % で、左右または上下の端が半円になります。</p>
    {:else if kind === "sideLines" && strokeless}<p>
        縦線は枠線と同じ線で描きます。「塗りと枠線」で枠線を「あり」にすると出ます。
      </p>{/if}
    <button type="submit">形を適用</button>
  </fieldset>
</form>

<style>
  form {
    margin-top: 16px;
  }
  h3 {
    font-size: 13px;
    margin: 0 0 10px;
  }
  fieldset {
    display: grid;
    gap: 10px;
    border: 0;
    margin: 0;
    padding: 0;
    min-width: 0;
  }
  [hidden] {
    display: none;
  }
  p {
    margin: 0;
    font-size: 12px;
    color: var(--banto-text-muted);
    line-height: 1.6;
  }
  button {
    justify-self: start;
    padding: 7px 10px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  fieldset:disabled {
    opacity: 0.55;
  }
  :is(input, select, button):focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
</style>
