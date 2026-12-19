<script lang="ts">
  import type { ScreenObject } from "../project";
  import type { createDraftGuard } from "./drafts.svelte";
  import BoolDisplayFields from "./BoolDisplayFields.svelte";
  import StateDisplayFields from "./StateDisplayFields.svelte";
  import {
    blinkFieldValues,
    boolDisplayUnknownColorWarning,
    DEFAULT_BOOL_DISPLAY,
  } from "./forms/bool-display";
  import { MAX_FORMAT_DECIMALS, MAX_UNIT_LENGTH } from "./forms/numeric-format";
  import {
    STATE_DISPLAY_FIELD,
    stateDisplayDraft,
  } from "./forms/state-display";
  import {
    ALARM_COLOR_DISPLAY_REASON,
    FOLLOWED_DISPLAY_REASON,
    TEXT_DISPLAY_MODES,
    textDisplayMode,
  } from "./forms/text-display";
  // 画面直下のタグを結合した Text の「表示」（#598 D5）。値（書式）・真偽・状態の
  // 3 つから 1 つを選び、1 回の適用で 1 履歴にする。欄は全部フォームに置いたまま、
  // 選んだものだけを見せる（下書きの欄の数を選択で変えない）。
  let {
    translationLocale,
    shape,
    catalogUnit,
    followers = 0,
    objectId,
    targetKey,
    locked,
    drafts,
    onsubmit,
  }: {
    translationLocale: "ja" | "en";
    shape: Extract<ScreenObject["shape"], { type: "text" }>;
    /** Unit of the bound tag in the tag list; the initial unit when unset. */
    catalogUnit?: string;
    /** 真偽の表示に従う状態色の追従先の数（真偽から替えられない）。 */
    followers?: number;
    objectId: string;
    targetKey: string;
    locked: boolean;
    drafts: ReturnType<typeof createDraftGuard>;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();
  const format = $derived(shape.format);
  const bool = $derived(shape.boolDisplay ?? DEFAULT_BOOL_DISPLAY);
  const suggested = $derived(!format && !!catalogUnit);
  const warning = $derived(boolDisplayUnknownColorWarning(shape.boolDisplay));
  const alarm = $derived(!!shape.alarmColor);
  const pinned = $derived(followers > 0 && !!shape.boolDisplay);
</script>

<form
  use:drafts.track={{
    displayMode: textDisplayMode(shape),
    decimals: format?.decimals === undefined ? "" : String(format.decimals),
    unit: format?.unit ?? (format ? "" : (catalogUnit ?? "")),
    [`trueTranslation_${translationLocale}`]:
      bool.true.textTranslations?.[translationLocale] ?? "",
    [`falseTranslation_${translationLocale}`]:
      bool.false.textTranslations?.[translationLocale] ?? "",
    trueText: bool.true.text,
    trueColor: bool.true.color,
    falseText: bool.false.text,
    falseColor: bool.false.color,
    ...blinkFieldValues("true", bool.true),
    ...blinkFieldValues("false", bool.false),
    unknownColor: bool.unknownColor,
    [STATE_DISPLAY_FIELD]: stateDisplayDraft(shape.stateDisplay),
  }}
  data-editor-form="text-display"
  data-object-id={objectId}
  data-target-key={targetKey}
  aria-label="値の表示"
  {onsubmit}
>
  <fieldset disabled={locked}>
    <legend>値の表示</legend>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label">表示</span><select
        class="banto-field-control"
        name="displayMode"
        aria-label="表示の種類"
        >{#each TEXT_DISPLAY_MODES as mode (mode.value)}<option
            value={mode.value}
            disabled={(mode.value !== "format" && alarm) ||
              (mode.value !== "bool" && pinned)}>{mode.label}</option
          >{/each}</select
      ></label
    >
    {#if alarm}<p class="reason" role="note">
        {ALARM_COLOR_DISPLAY_REASON}
      </p>{/if}
    {#if pinned}<p class="reason" role="note">
        {FOLLOWED_DISPLAY_REASON}
      </p>{/if}
    <div class="mode format" role="group" aria-label="値（書式）の欄">
      <div class="fields">
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">小数桁</span><select
            class="banto-field-control"
            name="decimals"
            aria-label="小数桁"
            ><option value="">そのまま</option
            >{#each Array.from({ length: MAX_FORMAT_DECIMALS + 1 }, (_, i) => i) as digits (digits)}<option
                value={String(digits)}>{digits}</option
              >{/each}</select
          ></label
        >
        <label class="banto-field banto-field--stacked"
          ><span class="banto-field-label">単位</span><input
            class="banto-field-control"
            name="unit"
            aria-label="単位"
            maxlength={MAX_UNIT_LENGTH}
            placeholder="例: m3/h"
          /></label
        >
      </div>
      {#if suggested}<p class="suggested">
          タグ一覧の単位（{catalogUnit}）を初期値として入れています。適用するまで表示には付きません。
        </p>{/if}
      <p>
        Goodの数値だけに書式を使い、単位は数値の後ろに空白を挟んで付けます。未接続・不良などのときは単位を付けません。両方を空（そのまま・単位なし）にして適用すると書式を解除します。
      </p>
    </div>
    <div class="mode bool" role="group" aria-label="真偽の欄">
      <BoolDisplayFields {translationLocale} mode={false} />
      <p>
        bit タグがGoodのときだけ true / false
        の文字と色を表示し、配置の単色指定より優先します。未接続・不良・更新停止・数値タグなどは理由の文字と取得不能の色にします（直前の色は使いません）。
      </p>
      {#if warning}<p class="warn" role="status">{warning}</p>{/if}
    </div>
    <div class="mode state" role="group" aria-label="状態の欄">
      <StateDisplayFields {translationLocale} />
      <p>
        整数のタグがGoodのとき、当たった行の文字と色を表示します。どの行にも当たらないときは「該当なし」、未接続・不良・更新停止・整数でない値などは理由の文字と取得不能の色にします。
      </p>
    </div>
    <button type="submit">表示を適用</button>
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
  /* 選んだ表示の欄だけを見せる。欄は残すので、下書きと元に戻すが選択に依らない。 */
  .mode {
    display: none;
    margin-top: 10px;
  }
  form:has(option[value="format"]:checked) .format,
  form:has(option[value="bool"]:checked) .bool,
  form:has(option[value="state"]:checked) .state {
    display: block;
  }
  .fields {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 8px;
  }
  p {
    color: var(--banto-text-muted);
    font-size: 12px;
    line-height: 1.6;
  }
  .reason,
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
