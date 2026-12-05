<script lang="ts">
  // 切替スイッチ（#312 W2a）。色はテーマの変数だけ。仕様: docs/design/runtime/screen-write-entry.md §4.2
  import type { EquipmentSlot } from "./equipment";
  import type { SwitchShape } from "./project";
  import type { SlotPresentation } from "./slot-presentation";
  import { switchPlan } from "./switch-shape";
  import { TEXT_FONT } from "./text-layout";
  let {
    shape,
    width,
    height,
    slot,
    display,
  }: {
    shape: SwitchShape;
    width: number;
    height: number;
    /** 配置の機器の種別の同じ名前の slot。Symbol 定義の編集中は無い。 */
    slot?: EquipmentSlot;
    display?: SlotPresentation;
  } = $props();
  const plan = $derived(switchPlan(shape, width, height, slot, display));
  const mark = $derived(Math.max(6, Math.min(shape.style.fontSize, height)));
</script>

<g
  data-switch
  data-switch-slot={shape.slotBinding.slotName}
  data-switch-state={plan.kind === "placeholder"
    ? "placeholder"
    : plan.unavailable
      ? "unavailable"
      : "good"}
>
  <title
    >切替スイッチ · {plan.heading}{plan.kind === "buttons" && plan.unavailable
      ? ` · ${display?.reason ?? "値を読めません"}`
      : ""}</title
  >
  {#if plan.kind === "placeholder"}
    <rect
      {width}
      {height}
      fill="var(--banto-surface)"
      stroke="var(--banto-border)"
      stroke-dasharray="4 3"
    />
    <svg {width} {height} overflow="hidden" pointer-events="none"
      ><text
        data-switch-heading
        x={width / 2}
        y={height / 2}
        dominant-baseline="central"
        text-anchor="middle"
        font-family={TEXT_FONT}
        font-size={shape.style.fontSize}
        font-weight={shape.style.fontWeight}
        fill="var(--banto-text-muted)">{plan.heading}</text
      ></svg
    >
  {:else}
    {#each plan.cells as cell, index (index)}
      <g
        data-switch-button={index}
        data-switch-lit={cell.lit ? "true" : "false"}
        ><rect
          x={cell.x}
          y={cell.y}
          width={cell.width}
          height={cell.height}
          fill={cell.lit
            ? "var(--banto-primary-solid)"
            : "var(--banto-surface)"}
          stroke={plan.unavailable
            ? "var(--banto-text-muted)"
            : cell.lit
              ? "var(--banto-primary-solid)"
              : "var(--banto-border)"}
          stroke-dasharray={plan.unavailable ? "4 3" : undefined}
        /><svg
          x={cell.x}
          y={cell.y}
          width={cell.width}
          height={cell.height}
          overflow="hidden"
          pointer-events="none"
          ><text
            x={cell.width / 2}
            y={cell.height / 2}
            dominant-baseline="central"
            text-anchor="middle"
            font-family={TEXT_FONT}
            font-size={shape.style.fontSize}
            font-weight={cell.lit ? "bold" : shape.style.fontWeight}
            fill={cell.lit ? "var(--banto-on-solid)" : "var(--banto-text)"}
            >{cell.label}</text
          ></svg
        ></g
      >
    {/each}
    {#if plan.unavailable}
      <g
        data-switch-unavailable
        transform={`translate(${width - mark / 2 - 1} ${mark / 2 + 1})`}
        ><circle r={mark / 2} fill="var(--banto-danger)" /><text
          dominant-baseline="central"
          text-anchor="middle"
          font-family={TEXT_FONT}
          font-size={mark * 0.8}
          font-weight="bold"
          fill="var(--banto-on-danger-solid)">!</text
        ></g
      >
    {/if}
  {/if}
</g>
