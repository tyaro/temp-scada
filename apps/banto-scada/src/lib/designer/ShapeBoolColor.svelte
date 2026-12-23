<script lang="ts">
  import TemplateResult from "./TemplateResult.svelte";
  import { tick } from "svelte";
  import { isAreaShape, type BoolColor, type ScreenObject } from "../project";
  import { supportsStateColor } from "../state-color";
  import { boolColorLabelColor, boolColorSwatches } from "../shape-label";
  import type { createDraftGuard } from "./drafts.svelte";
  import BoolDisplayFields from "./BoolDisplayFields.svelte";
  import {
    boolColorFormValues,
    boolColorOrDefault,
    parseBoolColor,
  } from "./forms/bool-color";
  // 画面直下の矩形・楕円・多角形・線の「タグの色」（#343 B3）。タグと真・偽・取得不能の色、
  // 真・偽それぞれの点滅。適用で 1 履歴。
  let {
    object,
    targetKey,
    locked,
    background,
    catalogAvailable,
    catalogNotice,
    drafts,
    onsubmit,
    onpicktag,
  }: {
    object: ScreenObject;
    targetKey: string;
    locked: boolean;
    /** 画面の背景色（文字の見本と既定の文字色の計算に使う）。 */
    background: string;
    catalogAvailable: boolean;
    catalogNotice: string;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
    /** 「タグを選択」の窓を開く。選んだタグは渡した欄へ入る。 */
    onpicktag: (input: HTMLInputElement) => void;
  } = $props();
  let tagInput = $state<HTMLInputElement>();
  const following = $derived(
    "stateColor" in object.shape && !!object.shape.stateColor,
  );
  const supported = $derived(supportsStateColor(object));
  const area = $derived(isAreaShape(object.shape));
  let formElement = $state<HTMLFormElement>();
  /**
   * 見本に使う、欄の今の色（読めない間は保存済み・既定の色）。入力のほか、確定値の反映
   * （元に戻す・やり直す。`drafts.track` の update はイベントを出さない）と Esc の取消
   * （reset イベント）のあとにも欄から読み直す。
   */
  let editing = $state.raw<BoolColor | undefined>(undefined);
  const shown = $derived(editing ?? boolColorOrDefault(object));
  const alpha = $derived(
    isAreaShape(object.shape) && object.shape.paint.fill.paint.type === "solid"
      ? object.shape.paint.fill.paint.alpha
      : 1,
  );
  /** 配置全体の不透明度。描画と同じく塗りと文字の両方に掛ける。 */
  const opacity = $derived(object.opacity ?? 1);
  const label = $derived(
    isAreaShape(object.shape) ? object.shape.label : undefined,
  );
  const labelColor = $derived(
    label?.color ?? boolColorLabelColor(shown, alpha, background, opacity),
  );
  function preview() {
    const form = formElement;
    if (!form) return;
    try {
      const data = new FormData(form);
      // 「使用しない」でも見本は色の欄の値で出す。
      data.set("boolDisplayMode", "enabled");
      if (!String(data.get("externalName") ?? "").trim())
        data.set("externalName", "-");
      editing = parseBoolColor(data)?.boolColor;
    } catch {
      editing = undefined;
    }
  }
  $effect(() => {
    // 確定値が変わったら、`drafts.track` が欄を書き換えた後に読み直す（未適用の欄は保たれる）。
    boolColorFormValues(object);
    void tick().then(preview);
  });
</script>

<form
  use:drafts.track={boolColorFormValues(object)}
  data-editor-form="bool-color"
  data-object-id={object.id}
  data-target-key={targetKey}
  aria-label="タグの色"
  bind:this={formElement}
  oninput={preview}
  onchange={preview}
  onreset={() => void tick().then(preview)}
  {onsubmit}
>
  <fieldset disabled={locked}>
    <legend>タグの色</legend>
    <div class="tag-binding">
      <label class="banto-field banto-field--stacked"
        ><span class="banto-field-label">タグ（外部名）</span><input
          class="banto-field-control"
          bind:this={tagInput}
          name="externalName"
          data-explicit-apply
          aria-label="タグの色のタグ（外部名）"
          maxlength="1024"
          placeholder="PLC01.Step.Heat"
        /></label
      >
      <button
        type="button"
        aria-label="タグの色のタグを選択"
        title="候補から bit のタグを選択"
        disabled={!catalogAvailable}
        onclick={() => tagInput && onpicktag(tagInput)}>…</button
      >
    </div>
    <TemplateResult />
    <p class="note">{catalogNotice}</p>
    <BoolDisplayFields texts={false} modeLabel="タグの色を使う" />
    {#if area}
      <ul class="swatches" aria-label="文字の見本">
        {#each boolColorSwatches(shown, alpha) as swatch (swatch.key)}
          <li>
            <span
              class="swatch"
              style:background-color={background}
              data-swatch={swatch.key}
              ><span class="placement" style:opacity
                ><span
                  class="fill"
                  style:background-color={swatch.color}
                  style:opacity={swatch.alpha}
                ></span><span class="text" style:color={labelColor}
                  >{label?.text || "文字"}</span
                ></span
              ></span
            >{swatch.label}
          </li>
        {/each}
      </ul>
    {/if}
    {#if following}
      <p class="warning">
        状態表示の色に追従しています。タグの色を使うには、先に「状態表示の色に追従」を「追従なし」にして解除してください。
      </p>
    {:else if !supported}
      <p class="warning">
        有効な単色塗りの図形で使えます。先に塗りを有効な単色にしてください。
      </p>
    {/if}
    <p>
      bit のタグがGoodのときだけ真・偽の色で{area
        ? "塗り"
        : "線と矢印"}を替えます。未接続・不良・更新停止・数値のタグなどは取得不能の色と破線の印で示します。{area
        ? "文字の色は変えません。どの色の上でも読める文字の色を選んでください。"
        : ""}「使用しない」を適用するとタグと色を外します。
    </p>
    <button type="submit">タグの色を適用</button>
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
  }
  legend {
    font-size: 13px;
    font-weight: 600;
    margin-bottom: 10px;
  }
  p {
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
  }
  p.warning {
    color: var(--banto-text);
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
  .swatches {
    list-style: none;
    margin: 10px 0 0;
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
    position: relative;
    display: inline-grid;
    place-items: center;
    width: 72px;
    height: 24px;
    border: 1px solid var(--banto-border);
    border-radius: 3px;
    overflow: hidden;
  }
  .swatch .placement {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
  }
  .swatch .fill {
    position: absolute;
    inset: 0;
  }
  .swatch .text {
    position: relative;
    font-size: 12px;
    white-space: nowrap;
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
  fieldset:disabled {
    opacity: 0.55;
  }
</style>
