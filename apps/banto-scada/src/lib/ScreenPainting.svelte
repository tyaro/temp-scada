<script lang="ts">
  import type { TrendDefinition } from "./trend-definitions";
  import type { EquipmentContext } from "./symbol-slots";
  import type { Screen, SymbolDefinition } from "./project";
  import type { TagReadings } from "./tag-presentation";
  import { objectTransform } from "./rotation";
  import { compositedOpacity } from "./opacity";
  import ScreenBackground from "./ScreenBackground.svelte";
  import ObjectPainting from "./ObjectPainting.svelte";
  import LineJunctionDots from "./LineJunctionDots.svelte";
  import BoolColorBadge from "./BoolColorBadge.svelte";
  import TagMarks from "./TagMarks.svelte";
  import type { TagoutDisplay } from "./tagout-marks";
  import { screenJunctions } from "./line-junction";
  import { screenHopPaths } from "./line-hop";
  import ScreenView from "./ScreenView.svelte";
  import type { LiveTrendHost } from "./history/live-trend-state.svelte";
  import { livePlacementPath } from "./history/live-demand";
  let {
    screen,
    screens,
    symbols,
    trends = [],
    onopentrend,
    equipmentContext,
    images,
    readings,
    live,
    tagout,
  }: {
    screen: Screen;
    screens: Screen[];
    symbols: SymbolDefinition[];
    trends?: readonly TrendDefinition[];
    onopentrend?: (objectId: string) => void;
    equipmentContext?: EquipmentContext;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    /** トレンドの常時表示（#359 L5）。運転表示の Popup の画面だけに渡す。 */
    live?: LiveTrendHost;
    /** 札の写し（#315 T4b）。札の機器の Symbol に印を重ねる（押せないが見える）。 */
    tagout?: TagoutDisplay;
  } = $props();
  const clipId = $props.id();
  const junctions = $derived(screenJunctions(screen.objects, readings));
  const hops = $derived(screenHopPaths(screen.objects, screen.lineHops));
</script>

<svg
  width="100%"
  height="100%"
  viewBox={`0 0 ${screen.width} ${screen.height}`}
  preserveAspectRatio="xMidYMid meet"
  overflow="hidden"
  pointer-events="none"
  data-screen-painting={screen.id}
>
  <defs
    ><clipPath id={clipId}
      ><rect width={screen.width} height={screen.height} /></clipPath
    ></defs
  >
  <g clip-path={`url(#${clipId})`}>
    <ScreenBackground {screen} {images} />
    {#each [...screen.objects]
      .filter((o) => o.visible !== false)
      .sort((a, b) => a.order - b.order) as object (object.id)}
      <g
        data-projected-object-id={object.id}
        transform={objectTransform(object)}
        opacity={compositedOpacity(object)}
      >
        {#if "width" in object && object.shape.type === "screenView"}
          {@const source = screens.find(
            (s) =>
              object.shape.type === "screenView" &&
              s.id === object.shape.screenId,
          )}
          {#if source}<ScreenView
              {source}
              {screens}
              width={object.width}
              height={object.height}
              {symbols}
              {images}
              {readings}
              {equipmentContext}
              {trends}
              {live}
              {tagout}
              livePath={live
                ? livePlacementPath("popup", screen.id, object.id)
                : undefined}
            />{/if}
        {:else}<ObjectPainting
            {onopentrend}
            {object}
            {screens}
            hopPath={hops.get(object.id)}
            screenObjects={screen.objects}
            background={screen.background}
            {symbols}
            {images}
            {readings}
            {equipmentContext}
            {trends}
            {live}
            livePath={live
              ? livePlacementPath("popup", screen.id, object.id)
              : undefined}
          />{/if}
      </g>
      <LineJunctionDots junctions={junctions.get(object.id)} />
    {/each}
    <!-- 取得不能の「!」の印（#343）は、後に描く線や分岐の点に隠れないよう最後に描く。 -->
    {#each [...screen.objects]
      .filter((o) => o.visible !== false)
      .sort((a, b) => a.order - b.order) as object (object.id)}
      <BoolColorBadge {object} {readings} transform={objectTransform(object)} />
    {/each}
    <TagMarks objects={screen.objects} {tagout} />
  </g>
</svg>
