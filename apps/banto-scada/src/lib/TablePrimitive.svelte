<script lang="ts">
  import { getShapeLanguage } from "./operator/shape-language";
  import type { TableShape } from "./project";
  import {
    tableActionBoxes,
    tableCellBoxes,
    tableEdges,
    tableGridHeight,
    tableSelectableRows,
  } from "./table";
  import { TEXT_FONT } from "./text-layout";
  import type { TagReadings } from "./tag-presentation";
  import { tableCellView, type TableSlotResolver } from "./table-cell-slot";
  import { stateBlink } from "./state-blink";
  let {
    shape,
    width,
    height,
    textColor,
    color,
    textAlpha,
    readings,
    slots,
  }: {
    shape: TableShape;
    /** 画面の表のセルが結合したタグの読取（外部名ごと）。 */
    readings?: TagReadings;
    /** Symbol 定義内の表のセルが結合した slot の読取（Symbol 配置ごと）。 */
    slots?: TableSlotResolver;
    width: number;
    height: number;
    /** セルに文字色がないときの色（配置の色）。 */
    textColor: string;
    /** 単色の Symbol 配置の色。文字と罫線をこの色にする（塗りは変えない）。 */
    color?: string;
    textAlpha?: number;
  } = $props();
  const language = getShapeLanguage();
  const PADDING = 4;
  const boxes = $derived(tableCellBoxes(shape, width, height));
  const xs = $derived(tableEdges(shape.columns, width));
  // 一括のボタン（#312 W4b）は配置の矩形の下端の帯に描き、格子はその上に描く。
  const gridHeight = $derived(tableGridHeight(shape, height));
  const ys = $derived(tableEdges(shape.rows, gridHeight));
  const selectable = $derived(tableSelectableRows(shape));
  const actionBoxes = $derived(tableActionBoxes(shape, width, height));
  /** 選択の列のチェックの箱の一辺（セルに収まる大きさ、文字サイズまで）。 */
  function checkSize(boxWidth: number, boxHeight: number) {
    return Math.max(
      0,
      Math.min(shape.style.fontSize, boxWidth - 4, boxHeight - 4),
    );
  }
  const anchor = $derived(
    shape.style.align === "left"
      ? "start"
      : shape.style.align === "right"
        ? "end"
        : "middle",
  );
  function textX(boxWidth: number) {
    return shape.style.align === "left"
      ? PADDING
      : shape.style.align === "right"
        ? boxWidth - PADDING
        : boxWidth / 2;
  }
  const grid = $derived.by(() => {
    if (!shape.border) return "";
    const inner = [
      ...xs.slice(1, -1).map((x) => `M${x} 0V${gridHeight}`),
      ...ys.slice(1, -1).map((y) => `M0 ${y}H${width}`),
    ];
    return inner.join("");
  });
</script>

<g
  data-table
  data-table-rows={shape.rows.length}
  data-table-columns={shape.columns.length}
>
  {#if shape.background}<rect
      data-table-background
      {width}
      height={gridHeight}
      fill={shape.background}
    />{/if}
  {#each boxes as box (`${box.row}:${box.column}`)}
    {@const view = tableCellView(box.cell, {
      readings,
      slots,
      language,
      textColor,
      color,
    })}
    <svg
      x={box.x}
      y={box.y}
      width={box.width}
      height={box.height}
      overflow="hidden"
      data-table-cell={`${box.row}:${box.column}`}
      data-table-cell-tag={box.cell.binding?.externalName}
      data-table-cell-slot={box.cell.slotBinding?.slotName}
      data-table-cell-state={view.state}
      data-table-cell-state-fill={view.stateFill ? "" : undefined}
    >
      {#if view.title}<title>{view.title}</title>{/if}
      {#if view.rectFill}<rect
          width={box.width}
          height={box.height}
          fill={view.rectFill}
          {@attach stateBlink(
            "fill",
            view.rectFill,
            view.stateFill ? view.blink : undefined,
          )}
        />{/if}
      {#if view.text}<text
          lang={view.textLang}
          data-table-text
          x={textX(box.width)}
          y={box.height / 2}
          dominant-baseline="central"
          text-anchor={anchor}
          font-family={TEXT_FONT}
          font-size={shape.style.fontSize}
          font-weight={shape.style.fontWeight}
          fill={view.textFill}
          fill-opacity={textAlpha}
          {@attach stateBlink(
            "fill",
            view.textFill,
            view.stateFill ? undefined : view.blink,
          )}>{view.text}</text
        >{/if}
      {#if shape.select?.column === box.column && selectable[box.row]}
        <!-- 行を選ぶチェック（#312 W4b）。選択の状態は W4c で持つので未選択の見た目。 -->
        {@const size = checkSize(box.width, box.height)}
        <rect
          data-table-select-box={box.row}
          x={(box.width - size) / 2}
          y={(box.height - size) / 2}
          width={size}
          height={size}
          rx={2}
          fill="var(--banto-surface)"
          stroke="var(--banto-text-muted)"
          stroke-width={1}
        />
      {/if}
    </svg>
  {/each}
  {#if shape.border}
    <path
      data-table-grid
      d={grid}
      fill="none"
      stroke={color ?? shape.border.color}
      stroke-width={shape.border.width}
    />
    <rect
      data-table-frame
      x={shape.border.width / 2}
      y={shape.border.width / 2}
      width={Math.max(0, width - shape.border.width)}
      height={Math.max(0, gridHeight - shape.border.width)}
      fill="none"
      stroke={color ?? shape.border.color}
      stroke-width={shape.border.width}
    />
  {/if}
  {#each actionBoxes as action (action.index)}
    <!-- 一括のボタン（#312 W4b）。押下・確認の小窓は W4c。それまで押せない見た目。 -->
    <svg
      x={action.x}
      y={action.y}
      width={action.width}
      height={action.height}
      overflow="hidden"
      data-table-action={action.index}
      aria-disabled="true"
    >
      <title>{action.label}</title>
      <rect
        x={0.5}
        y={0.5}
        width={Math.max(0, action.width - 1)}
        height={Math.max(0, action.height - 1)}
        rx={4}
        fill="var(--banto-surface)"
        stroke="var(--banto-border)"
        stroke-width={1}
      />
      <text
        data-table-action-label
        x={action.width / 2}
        y={action.height / 2}
        dominant-baseline="central"
        text-anchor="middle"
        font-family={TEXT_FONT}
        font-size={Math.min(shape.style.fontSize, action.height * 0.7)}
        font-weight={shape.style.fontWeight}
        fill="var(--banto-text-muted)">{action.label}</text
      >
    </svg>
  {/each}
</g>
