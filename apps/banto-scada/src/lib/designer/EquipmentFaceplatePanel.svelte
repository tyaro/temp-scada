<script lang="ts">
  import type { Snippet } from "svelte";
  import type {
    FaceplateControlPart,
    FaceplateLamp,
    FaceplatePanel,
  } from "../faceplate-panel";
  import EquipmentScaleBars from "./EquipmentScaleBars.svelte";

  /**
   * 機器の小窓の盤面（instrument-faceplate §1、#311 F4b）。並びは
   * `faceplatePanel` が決め、この部品は描くだけ。操作の部品
   * （`controls`）が無いときは読むだけの盤面になる。見た目は伝統的な計器の
   * 小窓に寄せる（細い区切り線で段を分け、数値は平らな行、灯は小さい文字）。
   * 色はすべて Banto のテーマの変数に従う。
   */
  let {
    panel,
    controls,
    notices,
  }: {
    panel: FaceplatePanel;
    /**
     * 1 つの slot の操作（`FaceplateControlPart`）。段 5 は `open`・`status`
     * （閉じても送信中・結果・応答を失った注意は消さない）、段 7 は
     * `chooser`（今のモードのボタン 1 つから選ぶ）か `stack`（縦積み）。
     */
    controls?: Snippet<[string, FaceplateControlPart]>;
    /**
     * 操作の注意（模擬・ログイン・押せない理由）。盤面の流れを切らないよう
     * 一番下（段 8 の下）に小さく出す。
     */
    notices?: Snippet;
  } = $props();

  /**
   * 入力と ▲▼ を開いている段 5 の行。行ごとに開け閉めする（入力中の値は
   * 操作の部品が slot ごとに持つので、閉じても消えない）。
   */
  let opened = $state<Record<string, boolean>>({});
  const isOpen = (name: string) => !!opened[name];
</script>

<!--
  Hub の模擬の値の印。灯は文字に値を持たないので、実の値と取り違えないよう
  点灯のまま横に出す（札・制御の形式・数値は値の文字に「SIM ·」が付く）。
-->
{#snippet sim(simulated: boolean)}{#if simulated}<span
      class="sim"
      data-faceplate-sim
      title="模擬の値（Hub の模擬）"
      ><span aria-hidden="true">SIM</span><span class="visually-hidden"
        >模擬</span
      ></span
    >{/if}{/snippet}

{#snippet lamp(item: FaceplateLamp, kind: "alarm" | "mode")}
  <span
    class="lamp {kind}"
    class:on={item.state === "on"}
    class:unavailable={item.state === "unavailable"}
    data-faceplate-lamp={item.name}
    data-lamp-state={item.state}
    data-lamp-simulated={item.simulated ? "" : undefined}
    title={item.simulated ? `${item.title} · 模擬` : item.title}
    >{item.text}{@render sim(
      item.simulated,
    )}{#if item.state === "unavailable"}<span class="missing" aria-hidden="true"
        >!</span
      >{/if}<span class="visually-hidden"
      >{item.state === "on"
        ? "点灯"
        : item.state === "off"
          ? "消灯"
          : "取得不能"}</span
    ></span
  >
{/snippet}

<section
  class="faceplate-panel"
  aria-label="機器の盤面"
  data-faceplate-kind={panel.kind}
>
  <div class="step head-row" data-faceplate-step="1">
    <!-- 札掛けの欄（#315 まで空欄）。 -->
    <div
      class="tag-space"
      data-faceplate-tag-space
      title="札掛け（未対応）"
    ></div>
    {#if panel.badge}
      <span
        class="badge"
        class:unavailable={panel.badge.state === "unavailable"}
        data-faceplate-badge={panel.badge.name}
        data-badge-state={panel.badge.state}
        data-badge-simulated={panel.badge.simulated ? "" : undefined}
        title={panel.badge.simulated
          ? `${panel.badge.title} · 模擬`
          : panel.badge.title}
        >{panel.badge.text}{#if panel.badge.state === "unavailable"}<span
            class="missing"
            aria-hidden="true">!</span
          >{/if}</span
      >
    {/if}
  </div>
  <div class="step identity" data-faceplate-step="2">
    <div class="code" data-faceplate-code>{panel.code}</div>
    <div class="name" data-faceplate-name>{panel.name}</div>
  </div>
  {#if panel.alarms.length}
    <div
      class="step lamps"
      data-faceplate-step="3"
      role="group"
      aria-label="警報の表示灯"
    >
      {#each panel.alarms as item (item.name)}{@render lamp(
          item,
          "alarm",
        )}{/each}
    </div>
  {/if}
  {#if panel.bars.length}
    <div class="step" data-faceplate-step="4">
      <EquipmentScaleBars bars={panel.bars} />
    </div>
  {/if}
  {#if panel.numbers.length}
    <ul class="step numbers" data-faceplate-step="5" aria-label="機器の数値">
      {#each panel.numbers as row (row.name)}
        {@const expandable = row.operable && !!controls}
        <li data-faceplate-number={row.name} data-slot-state={row.state}>
          {#if expandable}
            <button
              type="button"
              class="number"
              class:open={isOpen(row.name)}
              aria-expanded={isOpen(row.name)}
              title={isOpen(row.name) ? "閉じる" : "入力と増減を開く"}
              onclick={() => (opened[row.name] = !isOpen(row.name))}
            >
              <span class="chevron" aria-hidden="true"
                >{isOpen(row.name) ? "▾" : "▸"}</span
              ><span class="label">{row.label}</span><span class="value"
                >{row.value}{#if row.unit}{" "}<span class="unit"
                    >{row.unit}</span
                  >{/if}</span
              >
            </button>
            {#if controls}
              <!-- 閉じても送信中・結果・応答を失った注意は残す。 -->
              <div class="row-controls" class:open={isOpen(row.name)}>
                {@render controls(
                  row.name,
                  isOpen(row.name) ? "open" : "status",
                )}
              </div>
            {/if}
          {:else}
            <div class="number">
              <span class="chevron" aria-hidden="true"></span><span
                class="label">{row.label}</span
              ><span class="value"
                >{row.value}{#if row.unit}{" "}<span class="unit"
                    >{row.unit}</span
                  >{/if}</span
              >
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if panel.hbars.length}
    <div class="step" data-faceplate-step="6">
      <EquipmentScaleBars bars={panel.hbars} direction="right" />
    </div>
  {/if}
  {#if panel.modes.length}
    <div class="step modes" data-faceplate-step="7">
      {#each panel.modes as mode (mode.name)}
        {#if controls}
          {@render controls(mode.name, mode.chooser ? "chooser" : "stack")}
        {:else}
          <div
            class="mode"
            data-faceplate-mode={mode.name}
            data-mode-state={mode.state}
          >
            <span class="label">{mode.label}</span>
            <span class="value">{mode.text}</span>
          </div>
        {/if}
      {/each}
    </div>
  {/if}
  {#if panel.lamps.length || panel.control}
    <div class="step lamps mode-step" data-faceplate-step="8">
      {#if panel.lamps.length}
        <div class="lamp-row" role="group" aria-label="モードの表示灯">
          {#each panel.lamps as item (item.name)}{@render lamp(
              item,
              "mode",
            )}{/each}
        </div>
      {/if}
      {#if panel.control}
        <span
          class="control"
          class:unavailable={panel.control.state === "unavailable"}
          data-faceplate-control={panel.control.name}
          data-control-state={panel.control.state}
          data-control-simulated={panel.control.simulated ? "" : undefined}
          title={panel.control.simulated
            ? `${panel.control.title} · 模擬`
            : panel.control.title}
          >{panel.control.text}{#if panel.control.state === "unavailable"}<span
              class="missing"
              aria-hidden="true">!</span
            >{/if}</span
        >
      {/if}
    </div>
  {/if}
  {#if notices}{@render notices()}{/if}
</section>

<style>
  /*
   * 伝統的な計器の小窓に寄せる: 細い区切り線で段を分け、余白を詰める。
   * 色は Banto のテーマの変数だけ（明るい・ダークのどちらでも読める）。
   */
  .faceplate-panel {
    display: grid;
    gap: 0;
    padding: 4px 10px 6px;
    font-size: 12px;
    line-height: 1.35;
    color: var(--banto-text);
  }
  .step {
    padding: 4px 0;
    border-top: 1px solid var(--banto-border);
  }
  .step:first-child {
    border-top: none;
  }
  .head-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .tag-space {
    width: 40px;
    height: 16px;
    border: 1px dashed var(--banto-border);
    border-radius: 2px;
  }
  .badge,
  .control {
    padding: 0 6px;
    border: 1px solid var(--banto-border-strong, var(--banto-border));
    border-radius: 2px;
    background: var(--banto-surface);
    font-size: 11px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  /* 段 2: 機器番号を中央に大きく、名称をその下に小さく。 */
  .identity {
    border-top: none;
    padding: 0 0 4px;
    text-align: center;
  }
  .code {
    font-size: 17px;
    font-weight: 700;
    letter-spacing: 0.02em;
    overflow-wrap: anywhere;
  }
  .name {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    font-size: 11px;
    color: var(--banto-text-muted);
  }
  .lamps,
  .lamp-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 2px 6px;
  }
  /* 段 8: 灯の行の下に制御の形式を中央寄せ。 */
  .lamps.mode-step {
    flex-direction: column;
    gap: 3px;
  }
  .control {
    border-color: transparent;
    background: none;
    color: var(--banto-text-muted);
  }
  /* 灯は小さい文字。消灯は塗りも枠も無く控えめに、点灯だけテーマの色で塗る。 */
  .lamp {
    min-width: 3em;
    padding: 0 4px;
    border: 1px solid transparent;
    border-radius: 2px;
    background: none;
    color: var(--banto-text-muted);
    font-size: 11px;
    font-weight: 600;
    text-align: center;
  }
  /* 灯は Good の真だけで点ける。警報は危険の色、モードは主の色。 */
  .lamp.alarm.on {
    border-color: var(--banto-danger-solid);
    background: var(--banto-danger-solid);
    color: var(--banto-on-danger-solid);
  }
  .lamp.mode.on {
    border-color: var(--banto-primary-solid);
    background: var(--banto-primary-solid);
    color: var(--banto-on-solid);
  }
  /* 取得不能: 消灯に見せず、液位と同じ破線の枠と「!」で出す。 */
  .unavailable {
    border-style: dashed;
    border-color: var(--banto-text-muted);
    background: transparent;
    color: var(--banto-text-muted);
  }
  .missing {
    margin-left: 2px;
    color: var(--banto-caution);
    font-weight: 700;
  }
  /* 段 5: 項目名（左）と値・単位（右寄せ、等幅数字）の平らな行。 */
  .numbers {
    list-style: none;
    margin: 0;
  }
  .number {
    display: grid;
    grid-template-columns: 0.9em 1fr auto;
    align-items: baseline;
    gap: 4px;
    width: 100%;
    padding: 1px 2px;
    border: none;
    border-radius: 2px;
    background: none;
    color: var(--banto-text);
    font: inherit;
    text-align: left;
  }
  button.number {
    cursor: pointer;
  }
  button.number:hover,
  button.number.open {
    background: var(--banto-surface-subtle);
  }
  button.number:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .label {
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .value {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    text-align: right;
  }
  .unit {
    font-weight: 400;
  }
  .unit,
  .chevron {
    color: var(--banto-text-muted);
  }
  .chevron {
    font-size: 9px;
  }
  .row-controls {
    padding: 0 2px;
  }
  .row-controls.open {
    padding-bottom: 4px;
  }
  .sim {
    display: inline-block;
    margin: 0 4px 0 2px;
    padding: 0 3px;
    border: 1px dashed currentColor;
    border-radius: 2px;
    font-size: 9px;
    font-weight: 700;
    line-height: 1.3;
    vertical-align: middle;
  }
  .mode {
    display: flex;
    justify-content: space-between;
    gap: 8px;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
