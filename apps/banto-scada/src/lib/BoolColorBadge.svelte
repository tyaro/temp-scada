<script lang="ts">
  import {
    BOOL_COLOR_BADGE_DIAMETER,
    boolColorOf,
    polylineMidpoint,
    resolveBoolColorPaint,
    uprightBadgeTransform,
  } from "./bool-color-paint";
  import type { ScreenObject } from "./project";
  import type { TagReadings } from "./tag-presentation";

  /**
   * 取得不能の線の「!」の印（#343）。短い線・元から破線の線でも形で見分けられる。
   * 配置の opacity・色の α を掛けないよう、呼び元が opacity のグループの外
   * （同じ配置の変換）に置く。画面直下の Polyline で `boolColor` を持つときだけ描く。
   */
  let {
    object,
    readings,
    transform,
  }: {
    object: ScreenObject;
    readings?: TagReadings;
    /** 配置の変換（呼び元の opacity のグループと同じもの）。 */
    transform: string | undefined;
  } = $props();

  const paint = $derived(
    object.shape.type === "polyline" && boolColorOf(object)
      ? resolveBoolColorPaint(object, readings)
      : undefined,
  );
</script>

{#if paint?.unavailable && object.shape.type === "polyline"}<g
    {transform}
    data-bool-color-badge-for={object.id}
    pointer-events="none"
    ><g
      data-bool-color-unknown-badge
      transform={uprightBadgeTransform(
        polylineMidpoint(object.shape.points),
        object,
      )}
      ><circle
        r={BOOL_COLOR_BADGE_DIAMETER / 2}
        fill={paint.color}
        stroke={paint.unavailable.markColor}
        stroke-width="1.5"
      /><text
        text-anchor="middle"
        dominant-baseline="central"
        font-size="11"
        font-weight="bold"
        fill={paint.unavailable.markColor}>!</text
      ></g
    ></g
  >{/if}
