<script lang="ts">
  import { tick } from "svelte";
  import TemplateResult from "./TemplateResult.svelte";
  import type { Project, ScreenObject } from "../project";
  import {
    symbolTextFields,
    symbolTextFormValues,
  } from "./forms/text-argument";
  import type { createDraftGuard } from "./drafts.svelte";
  // Symbol 配置に入れる「配置ごとの文言」（#345 A3）。塗り・文字と同じく独立した draft を持つ。
  let {
    project,
    object,
    symbolId,
    targetKey,
    locked,
    drafts,
    onsubmit,
  }: {
    project: Project;
    object: ScreenObject;
    symbolId: string;
    targetKey: string;
    locked: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  const fields = $derived(symbolTextFields(project, object));
  const values = $derived(symbolTextFormValues(object, fields));
  const english = $derived(project.localization?.defaultLocale === "en");
  let form = $state<HTMLFormElement>();
  let composing = false;
  /** 欄に今ある値の有無と、文言が空か（未適用の入力を含む）。 */
  let shown = $state<Record<string, { set: boolean; empty: boolean }>>({});
  type Field = HTMLInputElement | HTMLTextAreaElement;
  const control = (name: string) =>
    form?.elements.namedItem(name) as Field | null | undefined;
  function read() {
    shown = Object.fromEntries(
      fields.map(({ id }) => [
        id,
        {
          set: control(`mode:${id}`)?.value === "value",
          empty: !control(`text:${id}`)?.value,
        },
      ]),
    );
  }
  function write(name: string, value: string) {
    const input = control(name);
    if (!input || input.value === value) return;
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  /** 値の無い欄は、入力すると値になり、消すと元（既定）へ戻る。値のある欄は、空にすると空の値になる。 */
  const typed = (id: string) =>
    write(
      `mode:${id}`,
      control(`text:${id}`)?.value ? "value" : values[`mode:${id}`],
    );
  function clear(id: string, mode: "default" | "value") {
    write(`text:${id}`, "");
    write(`translation:${id}`, "");
    write(`mode:${id}`, mode);
  }
  function textAreaKey(event: KeyboardEvent) {
    if (
      event.key !== "Enter" ||
      !(event.ctrlKey || event.metaKey) ||
      event.altKey
    )
      return;
    event.preventDefault();
    if (composing || event.isComposing || event.keyCode === 229) return;
    form?.requestSubmit();
  }
  $effect(() => {
    const target = form;
    for (const type of ["input", "change", "reset"])
      target?.addEventListener(type, read);
    return () => {
      for (const type of ["input", "change", "reset"])
        target?.removeEventListener(type, read);
    };
  });
  // 適用・元に戻すでは欄が基準値へ替わるだけで、イベントが来ない。
  $effect(() => {
    void values;
    void tick().then(read);
  });
</script>

{#if fields.length}
  <form
    bind:this={form}
    use:drafts.track={values}
    data-editor-form="symbol-text-values"
    data-object-id={object.id}
    data-symbol-id={symbolId}
    data-target-key={targetKey}
    aria-label="配置ごとの文言"
    oncompositionstart={() => (composing = true)}
    oncompositionend={() => (composing = false)}
    onsubmit={(event) => {
      if (composing) event.preventDefault();
      else onsubmit(event);
    }}
  >
    <h3>配置ごとの文言</h3>
    <fieldset disabled={locked}>
      {#each fields as field (field.id)}
        {@const state = shown[field.id]}
        <div class="field" role="group" aria-label={field.name}>
          <input type="hidden" name={`mode:${field.id}`} />
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">{field.name}</span><textarea
              class="banto-field-control"
              name={`text:${field.id}`}
              aria-label={`${field.name} の文言`}
              aria-describedby={`symbol-text-note-${field.id}`}
              placeholder={state?.set ? "" : field.defaultText}
              rows="2"
              wrap="off"
              maxlength="1000"
              oninput={() => typed(field.id)}
              onkeydown={textAreaKey}></textarea></label
          >
          <TemplateResult />
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label"
              >{field.name}の訳（{english ? "日本語" : "英語"}）</span
            ><textarea
              class="banto-field-control"
              name={`translation:${field.id}`}
              rows="2"
              wrap="off"
              maxlength="1000"
              onkeydown={textAreaKey}></textarea></label
          >
          <TemplateResult locale={english ? "ja" : "en"} />
          <p id={`symbol-text-note-${field.id}`}>
            {state?.set
              ? state.empty
                ? "この配置では文字を出しません。"
                : "この配置だけの文言です。"
              : "定義の既定の文言を出します。"}{field.used
              ? ""
              : " この定義では使われていません。"}
          </p>
          <div class="actions">
            <button
              type="button"
              aria-label={`${field.name} を既定に戻す`}
              disabled={!state?.set}
              onclick={() => clear(field.id, "default")}>既定に戻す</button
            >
            <button
              type="button"
              aria-label={`${field.name} の文字を出さない`}
              disabled={state?.set && state.empty}
              onclick={() => clear(field.id, "value")}>文字を出さない</button
            >
          </div>
        </div>
      {/each}
      <p>Enter で改行、Ctrl／⌘＋Enter か「文言を適用」で確定します。</p>
      <button type="submit">文言を適用</button>
    </fieldset>
  </form>
{/if}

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
    display: grid;
    gap: 10px;
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
  }
  .field {
    display: grid;
    gap: 6px;
    min-width: 0;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--banto-border);
  }
  textarea {
    width: 100%;
    min-width: 0;
    box-sizing: border-box;
    resize: vertical;
  }
  p {
    margin: 0;
    font-size: 11px;
    color: var(--banto-text-muted);
    overflow-wrap: anywhere;
  }
  button {
    padding: 7px;
    font: inherit;
    font-size: 12px;
    color: var(--banto-text);
    background: var(--banto-surface);
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    cursor: pointer;
  }
  button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  button:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .actions {
    display: flex;
    gap: 6px;
  }
</style>
