<script lang="ts">
  import type { TextBoolDisplay } from "../project";
  import type { createDraftGuard } from "./drafts.svelte";
  import BoolDisplayFields from "./BoolDisplayFields.svelte";
  import {
    blinkFieldValues,
    boolDisplayUnknownColorWarning,
    DEFAULT_BOOL_DISPLAY,
  } from "./forms/bool-display";
  let {
    display,
    hasFormat,
    hasAlarmColor = false,
    objectId,
    targetKey,
    locked,
    drafts,
    onsubmit,
  }: {
    display?: TextBoolDisplay;
    /** A Text with a numeric format cannot show a bool. */
    hasFormat: boolean;
    /** A Text with an alarm color cannot show a bool. */
    hasAlarmColor?: boolean;
    objectId: string;
    targetKey: string;
    locked: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  const shown = $derived(display ?? DEFAULT_BOOL_DISPLAY);
  const warning = $derived(boolDisplayUnknownColorWarning(display));
</script>

{#if hasAlarmColor}
  <section aria-label="bool の表示" class="unavailable">
    <h3>bool の表示</h3>
    <p>
      警報の色を持つTextでは使えません。bool
      の表示を使うには、先に警報の色を「使わない」にして解除してください。
    </p>
  </section>
{:else if hasFormat}
  <section aria-label="bool の表示" class="unavailable">
    <h3>bool の表示</h3>
    <p>
      数値の書式を持つTextでは使えません。bool
      の表示を使うには、先に数値の書式を解除してください。
    </p>
  </section>
{:else}
  <form
    use:drafts.track={{
      boolDisplayMode: display ? "enabled" : "disabled",
      trueText: shown.true.text,
      trueColor: shown.true.color,
      falseText: shown.false.text,
      falseColor: shown.false.color,
      ...blinkFieldValues("true", shown.true),
      ...blinkFieldValues("false", shown.false),
      unknownColor: shown.unknownColor,
    }}
    data-editor-form="bool-display"
    data-object-id={objectId}
    data-target-key={targetKey}
    aria-label="bool の表示"
    {onsubmit}
  >
    <fieldset disabled={locked}>
      <legend>bool の表示</legend>
      <BoolDisplayFields />
      <p>
        bit タグがGoodのときだけ true / false
        の文字と色を表示し、配置の単色指定より優先します。未接続・不良・更新停止・数値タグなどは理由の文字と取得不能の色にします（直前の色は使いません）。「使用しない」を適用すると指定を解除します。
      </p>
      {#if warning}<p class="warn" role="status">{warning}</p>{/if}
      <button type="submit">bool の表示を適用</button>
    </fieldset>
  </form>
{/if}

<style>
  form,
  section {
    margin-bottom: 16px;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--banto-border);
  }
  h3 {
    font-size: 13px;
    font-weight: 600;
    margin: 0 0 10px;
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
  .warn {
    color: var(--banto-warning, #d97706);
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
