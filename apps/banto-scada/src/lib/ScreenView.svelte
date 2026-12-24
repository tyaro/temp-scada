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
  import type { LiveTrendHost } from "./history/live-trend-state.svelte";
  import { liveEmbeddedPath } from "./history/live-demand";
  let {
    source,
    width,
    height,
    symbols,
    trends = [],
    screens = [],
    equipmentContext,
    images,
    readings,
    live,
    livePath,
    onopentrend,
    tagout,
    readless = false,
  }: {
    source: Screen;
    /** 画面の一覧に出す画面の名前を引く。 */
    screens?: readonly Screen[];
    width: number;
    height: number;
    symbols: SymbolDefinition[];
    trends?: readonly TrendDefinition[];
    equipmentContext?: EquipmentContext;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    /** トレンドの常時表示（#359 L5）。埋め込みの中の配置も需要を出す。 */
    live?: LiveTrendHost;
    /** この埋め込みの配置の path（`live` と組で渡す）。子は `/子の ID` を足す。 */
    livePath?: string;
    /** 埋め込みの中のトレンドの履歴を開く（運転表示の主画面・枠だけ。表示確認とその小窓の埋め込みは表示専用のまま。#359 L5a）。
     * 外側は表示専用（`pointer-events="none"`）のまま、トレンドの押し所だけが受ける。 */
    onopentrend?: (objectId: string) => void;
    /** 札の写し（#315 T4b）。札の機器の Symbol に印を重ねる（押せないが見える）。 */
    tagout?: TagoutDisplay;
    /** 読取の無い所（編集画面）の描画。真偽・状態の表示を持つ Text は元の文言を出す（#598 D3）。 */
    readless?: boolean;
  } = $props();
  const clipId = $props.id();
  const junctions = $derived(screenJunctions(source.objects, readings));
  const hops = $derived(screenHopPaths(source.objects, source.lineHops));
</script>

<svg
  {width}
  {height}
  viewBox={`0 0 ${source.width} ${source.height}`}
  preserveAspectRatio="xMidYMid meet"
  overflow="hidden"
  pointer-events="none"
  data-screen-view={source.id}
>
  <defs
    ><clipPath id={clipId}
      ><rect width={source.width} height={source.height} /></clipPath
    ></defs
  >
  <g clip-path={`url(#${clipId})`}>
    <ScreenBackground screen={source} {images} />
    {#each [...source.objects]
      .filter((o) => o.visible !== false)
      .sort((a, b) => a.order - b.order) as child (child.id)}
      <g
        data-source-object-id={child.id}
        transform={objectTransform(child)}
        opacity={compositedOpacity(child)}
      >
        <ObjectPainting
          object={child}
          {screens}
          hopPath={hops.get(child.id)}
          screenObjects={source.objects}
          background={source.background}
          {symbols}
          {images}
          {readings}
          {equipmentContext}
          {trends}
          {onopentrend}
          {readless}
          live={livePath !== undefined ? live : undefined}
          livePath={livePath !== undefined
            ? liveEmbeddedPath(livePath, child.id)
            : undefined}
        />
      </g>
      <LineJunctionDots junctions={junctions.get(child.id)} />
    {/each}
    <!-- 取得不能の「!」の印（#343）は、後に描く線や分岐の点に隠れないよう最後に描く。 -->
    {#each [...source.objects]
      .filter((o) => o.visible !== false)
      .sort((a, b) => a.order - b.order) as child (child.id)}
      <BoolColorBadge
        object={child}
        {readings}
        transform={objectTransform(child)}
      />
    {/each}
    <TagMarks objects={source.objects} {tagout} />
  </g>
</svg>
