<script lang="ts">
  import { getBounds, type ScreenObject } from "./project";
  import { diagramTagMark, type TagoutDisplay } from "./tagout-marks";

  /**
   * 工程図の上の札の印（equipment-tagout §7、#315 T4b）。札の掛かっている機器の
   * Symbol の配置の外接矩形の右上に、テーマの警告色の札の形と「札」の文字を
   * 重ねる。色だけに頼らず形と文字で示す。押せない（当たりを持たない）。
   * 画面の座標で描くので、配置より後（最後）に置く。保存形式は変えない。
   */
  let {
    objects,
    tagout,
  }: {
    objects: readonly ScreenObject[];
    tagout: TagoutDisplay | undefined;
  } = $props();

  const marks = $derived(
    tagout
      ? objects.flatMap((object) => {
          if (object.visible === false || object.shape.type !== "symbol")
            return [];
          const mark = diagramTagMark(tagout, object.shape.equipmentId);
          if (!mark) return [];
          const bounds = getBounds(object);
          const size = Math.max(
            12,
            Math.min(22, Math.min(bounds.width, bounds.height) * 0.35),
          );
          return [
            {
              objectId: object.id,
              mark,
              size,
              x: object.x + bounds.x + bounds.width - size * 0.75,
              y: object.y + bounds.y - size * 0.3,
            },
          ];
        })
      : [],
  );
</script>

{#each marks as item (item.objectId)}
  {@const s = item.size}
  <g
    class="tag-mark"
    transform={`translate(${item.x} ${item.y})`}
    pointer-events="none"
    role="img"
    aria-label={item.mark.label}
    data-diagram-tag={item.objectId}
    data-diagram-tag-id={item.mark.tagId}
  >
    <title>{item.mark.title}</title>
    <!-- 札の形（上に紐の穴、下が尖る）。 -->
    <path
      class="tag-body"
      d={`M${s * 0.15} 0H${s * 0.85}L${s} ${s * 0.2}V${s * 1.05}L${s / 2} ${s * 1.3}L0 ${s * 1.05}V${s * 0.2}Z`}
      stroke-width={Math.max(1, s / 12)}
    />
    <circle class="tag-hole" cx={s / 2} cy={s * 0.2} r={s * 0.08} />
    <text
      x={s / 2}
      y={s * 0.7}
      text-anchor="middle"
      dominant-baseline="central"
      font-size={s * 0.62}
      font-weight="bold">札</text
    >
  </g>
{/each}

<style>
  .tag-body {
    fill: var(--banto-warning-tint);
    stroke: var(--banto-warning);
    stroke-linejoin: round;
  }
  .tag-hole {
    fill: var(--banto-warning);
  }
  .tag-mark text {
    fill: var(--banto-warning-tint-text);
  }
</style>
