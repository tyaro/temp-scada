<script lang="ts">
  import type { ScreenObject, SymbolDefinition } from "./project";
  import { objectTransform, readableChild } from "./rotation";
  import type { PressWriteTarget } from "./press-write";

  /**
   * Symbol の配置の上の、押すとその場で書く要素の当たりと枠（screen-write-entry
   * §5.4、#312 W1b）。ObjectPainting と同じ viewBox・子の変換で重ね、配置全体の
   * 当たり（機器の小窓）より前に置く。枠は F5b のセルと同じテーマの色だけで
   * 描き、Project の色は持たない。最後の結果が `ok` 以外なら「!」と理由を出す。
   * 切替スイッチ（W2b）はボタンごとに枠を持ち、印は最初のボタンの左上に
   * 1 つだけ（右上は W2a の品質の「!」）。
   */
  let {
    object,
    definition,
    targets,
    label,
    marks,
    onpress,
  }: {
    object: ScreenObject & { width: number; height: number };
    definition: SymbolDefinition;
    targets: readonly PressWriteTarget[];
    /** 機器番号（`aria-label` の頭）。 */
    label: string;
    /** 要素の鍵 → 結果の印の文。 */
    marks: (target: PressWriteTarget) => string | undefined;
    onpress: (target: PressWriteTarget, origin: SVGElement) => void;
  } = $props();

  /** 要素の名前（切替スイッチはどのボタンかを足す）。 */
  function name(target: PressWriteTarget): string {
    return target.button
      ? `${label} ${target.label} ${target.button.label}`
      : `${label} ${target.label}`;
  }
  /** 印を描くか（切替スイッチは最初のボタンだけ）。 */
  function marked(target: PressWriteTarget): boolean {
    return !target.button || target.button.index === 0;
  }
  function press(target: PressWriteTarget, event: Event) {
    event.stopPropagation();
    onpress(target, event.currentTarget as SVGElement);
  }
</script>

<svg
  width={object.width}
  height={object.height}
  viewBox={`0 0 ${definition.width} ${definition.height}`}
  preserveAspectRatio="xMidYMid meet"
  overflow="visible"
  data-press-write-layer
>
  {#each targets as target (target.key)}
    {@const child = definition.objects.find(
      (item) => item.id === target.childId,
    )}
    {@const mark = marks(target)}
    {#if child}
      <g transform={objectTransform(readableChild(child, object))}>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (role は button) -->
        <rect
          class="press-write"
          x={target.box.x + 1}
          y={target.box.y + 1}
          width={Math.max(0, target.box.width - 2)}
          height={Math.max(0, target.box.height - 2)}
          rx="2"
          fill="transparent"
          pointer-events="all"
          role="button"
          tabindex="0"
          aria-label={`${name(target)} を書く`}
          data-press-write={target.slotName}
          data-press-write-button={target.button?.index}
          data-press-write-key={target.key}
          data-press-write-cell={target.cell
            ? `${target.cell.row}:${target.cell.column}`
            : undefined}
          data-press-write-mark={mark && marked(target) ? "" : undefined}
          onclick={(event) => press(target, event)}
          onkeydown={(event) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              if (!event.repeat) press(target, event);
              else event.stopPropagation();
            }
          }}
          ><title>{mark ? `${name(target)}\n${mark}` : name(target)}</title
          ></rect
        >
        {#if mark && marked(target)}
          {@const r = Math.min(7, target.box.height / 3)}
          <g
            class="press-mark"
            transform={`translate(${target.button ? target.box.x + r : target.box.x + target.box.width - r} ${target.box.y + r})`}
            pointer-events="none"
            data-press-write-result-mark={target.markKey ?? target.key}
            ><circle {r} /><text
              text-anchor="middle"
              dominant-baseline="central"
              font-size={r * 1.5}>!</text
            ></g
          >
        {/if}
      </g>
    {/if}
  {/each}
</svg>

<style>
  .press-write {
    cursor: pointer;
    stroke: var(--banto-border);
    stroke-width: 1px;
    vector-effect: non-scaling-stroke;
  }
  .press-write:hover {
    stroke: var(--banto-primary);
  }
  .press-write:focus {
    outline: none;
  }
  .press-write:focus-visible {
    stroke: var(--banto-primary);
    stroke-width: 3px;
  }
  .press-mark circle {
    fill: var(--banto-danger);
  }
  .press-mark text {
    fill: var(--banto-surface);
    font-weight: bold;
  }
</style>
