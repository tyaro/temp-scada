<script lang="ts">
  import { untrack } from "svelte";
  import type { SlotStateLabel } from "../equipment";
  import type { TextStateDisplay } from "../project";
  import {
    STATE_ROW_LIMIT,
    addStateRow,
    blinkMode,
    blinkPatch,
    exampleStateDisplay,
    labelProblem,
    moveStateRow,
    nextMatch,
    parseMatch,
    stateRowProblem,
    type BlinkMode,
  } from "../slot-display-edit";
  import {
    STATE_DISPLAY_FIELD,
    emptyTextStateDisplay,
    readStateDisplayDraft,
    stateDisplayDraft,
    stateUnknownColorProblem,
  } from "./forms/state-display";
  // 状態の表（#598 D6）の共有の欄。画面直下の Text の「表示」（S2）と図形の中の文字（S4）で使う。
  // 値は hidden の入力 1 つ（JSON、`forms/state-display.ts`）に持ち、呼び元のフォームの
  // 下書き（drafts.track）はその文字列を保存値と比べる。見える欄は囲むフォームに属させず
  // （存在しないフォームの form 属性）、行の追加・削除・並べ替えでも下書きの欄の数は変わらない。
  // 欄の変更で JSON を書き換えて input を出し、JSON が外から変わったら（適用・取り消し・
  // 元に戻す）表へ写す（表のセルの状態表示 `TableCellStates.svelte` と同じ結び方）。
  let {
    translationLocale,
    name = STATE_DISPLAY_FIELD,
  }: {
    translationLocale: "ja" | "en";
    /** hidden の項目名。 */
    name?: string;
  } = $props();
  const DETACHED = "state-display-detached";
  const id = $props.id();
  let store = $state<HTMLInputElement>();
  let display = $state.raw<TextStateDisplay>(emptyTextStateDisplay());
  const unit = $derived(display.source === "bits" ? "ビット" : "値");
  const sameColor = $derived(stateUnknownColorProblem(display));
  /** 入力中の行の値（"-" などの途中を数に置き換えない）。離れたら消す。 */
  let typing = $state<{ index: number; text: string }>();

  function load() {
    if (!store) return;
    const next = readStateDisplayDraft(store.value);
    if (stateDisplayDraft(next) !== stateDisplayDraft(display)) display = next;
  }
  // hidden の入力の value は value 属性を映すので、drafts の書き込み（update・restore）を
  // 属性の変化で拾う。
  $effect(() => {
    if (!store) return;
    untrack(load);
    const observer = new MutationObserver(load);
    observer.observe(store, { attributes: true, attributeFilter: ["value"] });
    return () => observer.disconnect();
  });

  function set(next: TextStateDisplay) {
    display = next;
    if (!store) return;
    const text = stateDisplayDraft(next);
    if (store.value === text) return;
    store.value = text;
    store.dispatchEvent(new Event("input", { bubbles: true }));
  }
  /** 行を丸ごと置く（点滅を外すと項目を消すため、差分を重ねない）。 */
  function setRow(index: number, next: TextStateDisplay["rows"][0]) {
    set({
      ...display,
      rows: display.rows.map((row, at) => (at === index ? next : row)),
    });
  }
  /** blinkPatch の undefined は項目を消す。 */
  function merged<T extends SlotStateLabel>(
    label: T,
    patch: Partial<SlotStateLabel>,
  ): T {
    const next = { ...label, ...patch };
    for (const key of ["blink", "blinkColor"] as const)
      if (next[key] === undefined) delete next[key];
    return next;
  }
</script>

{#snippet label(
  title: string,
  value: SlotStateLabel,
  change: (patch: Partial<SlotStateLabel>) => void,
)}
  {@const problem = labelProblem(value)}
  <input
    class="text"
    form={DETACHED}
    aria-label={`${title}の文字`}
    placeholder="（文字なし）"
    maxlength={64}
    value={value.text}
    aria-invalid={problem?.startsWith("文字") ? "true" : undefined}
    oninput={(event) => change({ text: event.currentTarget.value })}
  /><input
    class="text"
    form={DETACHED}
    aria-label={`${title}の文字の訳（${translationLocale}）`}
    placeholder={`訳（${translationLocale}）`}
    maxlength={64}
    value={value.textTranslations?.[translationLocale] ?? ""}
    oninput={(event) => {
      const text = event.currentTarget.value;
      change({
        textTranslations: /[^\s\u0085]/u.test(text)
          ? { [translationLocale]: text }
          : undefined,
      });
    }}
  /><input
    class="color"
    type="color"
    form={DETACHED}
    aria-label={`${title}の色`}
    value={value.color}
    oninput={(event) => change({ color: event.currentTarget.value })}
  /><span
    class="preview"
    aria-hidden="true"
    style:color={value.color}
    style:border-color={value.color}>{value.text || "■"}</span
  ><select
    class="blink"
    form={DETACHED}
    aria-label={`${title}の点滅`}
    value={blinkMode(value)}
    onchange={(event) =>
      change(blinkPatch(event.currentTarget.value as BlinkMode, value))}
    ><option value="none">点滅しない</option><option value="fade"
      >点滅（色 ⇄ 薄く）</option
    ><option value="color">点滅（色 ⇄ 2つめの色）</option></select
  >{#if value.blink && value.blinkColor !== undefined}<input
      class="color blink-color"
      type="color"
      form={DETACHED}
      aria-label={`${title}の点滅の2つめの色`}
      title="点滅の2つめの色"
      value={value.blinkColor}
      oninput={(event) => change({ blinkColor: event.currentTarget.value })}
    />{/if}
{/snippet}

<input type="hidden" {name} bind:this={store} />
<div class="display" role="group" aria-label="状態の表">
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">元の値</span><select
      class="banto-field-control"
      form={DETACHED}
      aria-label="状態の元の値"
      value={display.source}
      onchange={(event) =>
        set({
          ...display,
          source: event.currentTarget.value as TextStateDisplay["source"],
        })}
      ><option value="value">ワードの値が一致</option><option value="bits"
        >ワード内のビットが立っている</option
      ></select
    ></label
  >
  <p class="hint" id={`${id}-hint`}>
    上の行から順に見て、最初に当たった行を表示します。{display.source === "bits"
      ? "故障など優先するビットを上に置きます。"
      : ""}
  </p>
  {#if display.rows.length}
    <div class="rows" aria-describedby={`${id}-hint`}>
      <div class="row head" aria-hidden="true">
        <span>{unit}</span><span class="text">文字</span><span>色</span>
      </div>
      {#each display.rows as row, index (index)}
        {@const problem = stateRowProblem(display, index)}
        {@const title = `行${index + 1}`}
        <div class="row" data-state-row={index}>
          <input
            class="match"
            form={DETACHED}
            inputmode="numeric"
            aria-label={`${title}の${unit}`}
            value={typing?.index === index
              ? typing.text
              : Number.isFinite(row.match)
                ? String(row.match)
                : ""}
            aria-invalid={problem &&
            !problem.startsWith("文字") &&
            !problem.startsWith("色")
              ? "true"
              : undefined}
            oninput={(event) => {
              const text = event.currentTarget.value;
              typing = { index, text };
              setRow(index, { ...row, match: parseMatch(text) });
            }}
            onblur={() => (typing = undefined)}
          />
          {@render label(title, row, (patch) =>
            setRow(index, merged(row, patch)),
          )}
          <span class="tools">
            <button
              type="button"
              aria-label={`${title}を上へ`}
              title="上へ（優先を上げる）"
              disabled={index === 0}
              onclick={() =>
                set({ ...display, ...moveStateRow(display, index, -1) })}
              >↑</button
            ><button
              type="button"
              aria-label={`${title}を下へ`}
              title="下へ（優先を下げる）"
              disabled={index === display.rows.length - 1}
              onclick={() =>
                set({ ...display, ...moveStateRow(display, index, 1) })}
              >↓</button
            ><button
              type="button"
              aria-label={`${title}を削除`}
              title="この行を削除"
              onclick={() =>
                set({
                  ...display,
                  rows: display.rows.filter((_, at) => at !== index),
                })}>×</button
            >
          </span>
          {#if problem}<small class="problem" role="alert">{problem}</small
            >{/if}
        </div>
      {/each}
    </div>
  {/if}
  <div class="actions">
    <button
      type="button"
      disabled={display.rows.length >= STATE_ROW_LIMIT ||
        nextMatch(display) === undefined}
      onclick={() => set({ ...display, ...addStateRow(display) })}
      >状態の行を追加</button
    >
    {#if !display.rows.length}
      <button
        type="button"
        title="停止・運転・故障の行を入れます。後から直せます"
        onclick={() =>
          set({ ...display, ...exampleStateDisplay(display.source) })}
        >例を入れる</button
      >
    {/if}
  </div>
  <div class="rows">
    <div class="row">
      <span class="match">該当なし</span>
      {@render label("該当なし", display.otherwise, (patch) =>
        set({ ...display, otherwise: merged(display.otherwise, patch) }),
      )}
    </div>
  </div>
  <label class="unknown"
    >取得不能の色<input
      class="color"
      type="color"
      form={DETACHED}
      aria-label="取得不能の色"
      value={display.unknownColor}
      aria-invalid={sameColor ? "true" : undefined}
      oninput={(event) =>
        set({ ...display, unknownColor: event.currentTarget.value })}
    /></label
  >
  {#if sameColor}<small class="problem" role="alert">{sameColor}</small>{/if}
</div>

<style>
  .display {
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  .rows {
    display: grid;
    gap: 4px;
  }
  /* 狭いパネルに収める（機器種別の状態の欄 `SlotDisplayEditor.svelte` と同じ並び）。 */
  .row {
    display: grid;
    grid-template-columns: 52px minmax(0, 1fr) 46px 30px;
    grid-auto-flow: row dense;
    gap: 4px;
    align-items: center;
    padding-bottom: 4px;
    border-bottom: 1px dashed var(--banto-border);
  }
  .row.head {
    color: var(--banto-text-muted);
    padding: 0;
    border: 0;
  }
  .row > .text {
    grid-column: 2 / 4;
  }
  .row > .preview {
    grid-column: 1 / 3;
    justify-self: start;
    max-width: 100%;
  }
  .row > .tools {
    grid-column: 3 / 5;
    justify-content: end;
  }
  .row > .blink {
    grid-column: 1 / 4;
    min-width: 0;
  }
  .row > .blink-color {
    grid-column: 4;
  }
  span.match {
    color: var(--banto-text-muted);
    padding: 0 2px;
  }
  input,
  select {
    min-width: 0;
    padding: 5px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
  }
  .color {
    padding: 1px;
    height: 28px;
    width: 30px;
  }
  .preview {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-left: 3px solid;
    padding-left: 4px;
    font-weight: 600;
  }
  .tools {
    display: flex;
    gap: 2px;
  }
  .tools button,
  .actions button {
    padding: 4px 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    font: inherit;
    font-size: 12px;
  }
  .tools button {
    width: 24px;
    padding: 2px 0;
    text-align: center;
  }
  .problem {
    grid-column: 1 / -1;
    color: var(--banto-danger);
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  .hint {
    margin: 0;
    color: var(--banto-text-muted);
  }
  .unknown {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  [aria-invalid="true"] {
    border-color: var(--banto-danger);
  }
</style>
