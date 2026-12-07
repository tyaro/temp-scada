<script lang="ts">
  import type { TableShape } from "./project";
  import { tableActionBoxes } from "./table";
  import { tableSelectBoxes } from "./table-batch-run";

  /**
   * 画面直下の表の、行を選ぶチェックと一括のボタンの当たり（screen-write-entry
   * §6、#312 W4d）。TablePrimitive の描画の上に表の配置のローカル座標で重ねる。
   * チェックの当たりは選択の列のセル全体（タッチで押しやすく）、選んだ行は箱に
   * 印を描く。ボタンは押すと確認の小窓を開き、操作名の全文はその見出しで
   * 確かめる（`<title>` はタッチで見られない、#474 オーナー）。色はテーマだけ。
   * 札の機器の行（#315 T4b）は箱を押せない見た目（破線の警告色の枠）にする。
   * 選ぶことはでき、確認の小窓で「書けない」と理由を出して要求から外す。
   */
  let {
    shape,
    width,
    height,
    selected,
    code,
    blocked,
    onselect,
    onaction,
  }: {
    shape: TableShape;
    width: number;
    height: number;
    /** 選んだ行（表の行の番号）。 */
    selected: readonly number[];
    /** 機器番号（`aria-label` 用）。 */
    code: (equipmentId: string) => string;
    /** 札で書けない行の理由（機器の id から、#315 T4b）。書けるときは null。 */
    blocked?: (equipmentId: string) => string | null;
    onselect: (row: number) => void;
    onaction: (index: number, origin: SVGElement) => void;
  } = $props();
  const boxes = $derived(tableSelectBoxes(shape, width, height));
  const actions = $derived(tableActionBoxes(shape, width, height));
  function size(boxWidth: number, boxHeight: number) {
    return Math.max(
      0,
      Math.min(shape.style.fontSize, boxWidth - 4, boxHeight - 4),
    );
  }
  function keydown(event: KeyboardEvent, run: () => void) {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    event.stopPropagation();
    // 押しっぱなしで繰り返さない（W1b と同じ）。
    if (!event.repeat) run();
  }
</script>

<svg
  {width}
  {height}
  viewBox={`0 0 ${width} ${height}`}
  overflow="visible"
  data-table-batch-layer
>
  {#each boxes as box (box.row)}
    {@const checked = selected.includes(box.row)}
    {@const s = size(box.width, box.height)}
    {@const tagBlock = blocked?.(box.equipmentId) ?? null}
    <g transform={`translate(${box.x} ${box.y})`}>
      {#if tagBlock !== null}
        <rect
          class="tag-blocked"
          pointer-events="none"
          x={(box.width - s) / 2}
          y={(box.height - s) / 2}
          width={s}
          height={s}
          rx={2}
          data-table-select-tagout={box.row}
        />
      {/if}
      {#if checked}
        <g pointer-events="none" data-table-select-checked={box.row}>
          <rect
            class="checked-box"
            x={(box.width - s) / 2}
            y={(box.height - s) / 2}
            width={s}
            height={s}
            rx={2}
          />
          <path
            class="checked-mark"
            d={`M${box.width / 2 - s * 0.3} ${box.height / 2}l${s * 0.22} ${s * 0.24}l${s * 0.38} ${-s * 0.46}`}
            fill="none"
            stroke-width={Math.max(1.5, s / 8)}
          />
        </g>
      {/if}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (role は checkbox) -->
      <rect
        class="batch-hit"
        width={box.width}
        height={box.height}
        fill="transparent"
        pointer-events="all"
        role="checkbox"
        tabindex="0"
        aria-checked={checked}
        aria-label={`${code(box.equipmentId) || `${box.row + 1} 行目`} を選ぶ`}
        data-table-select={box.row}
        onclick={(event) => {
          event.stopPropagation();
          onselect(box.row);
        }}
        onkeydown={(event) => keydown(event, () => onselect(box.row))}
        >{#if tagBlock !== null}<title>{tagBlock}</title>{/if}</rect
      >
    </g>
  {/each}
  {#each actions as action (action.index)}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (role は button) -->
    <rect
      class="batch-hit batch-action"
      x={action.x + 0.5}
      y={action.y + 0.5}
      width={Math.max(0, action.width - 1)}
      height={Math.max(0, action.height - 1)}
      rx={4}
      fill="transparent"
      pointer-events="all"
      role="button"
      tabindex="0"
      aria-label={action.label}
      data-table-batch-action={action.index}
      onclick={(event) => {
        event.stopPropagation();
        onaction(action.index, event.currentTarget as SVGElement);
      }}
      onkeydown={(event) =>
        keydown(event, () =>
          onaction(action.index, event.currentTarget as SVGElement),
        )}><title>{action.label}</title></rect
    >
  {/each}
</svg>

<style>
  /* 押せるときは TablePrimitive の押せない見た目（薄い文字）をやめる。 */
  :global(
    [data-object-id]:has([data-table-batch-layer]) [data-table-action-label]
  ) {
    fill: var(--banto-text);
  }
  .batch-hit {
    cursor: pointer;
    stroke: transparent;
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
  }
  .batch-hit:hover {
    stroke: var(--banto-primary);
  }
  .batch-action {
    stroke: var(--banto-border);
  }
  .batch-hit:focus {
    outline: none;
  }
  .batch-hit:focus-visible {
    stroke: var(--banto-primary);
    stroke-width: 3px;
  }
  .tag-blocked {
    fill: var(--banto-warning-tint);
    stroke: var(--banto-warning);
    stroke-dasharray: 3 2;
    vector-effect: non-scaling-stroke;
  }
  .checked-box {
    fill: var(--banto-primary);
    stroke: var(--banto-primary);
  }
  .checked-mark {
    stroke: var(--banto-surface);
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
