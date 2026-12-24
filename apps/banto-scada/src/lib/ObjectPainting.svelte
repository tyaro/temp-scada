<script lang="ts">
  import type { TrendDefinition } from "./trend-definitions";
  import { resolveEquipmentProperty } from "./equipment-property";
  import { resolveScreenStatePaint, resolveStatePaint } from "./state-color";
  import {
    resolveSymbolSlot,
    resolveTableEquipmentSlot,
    symbolEquipmentSlot,
    type EquipmentContext,
  } from "./symbol-slots";
  import { definedSlotState } from "./slot-state";
  import { shapeSlotNames } from "./shape-bindings";
  import { textArgumentOf, withSymbolText } from "./symbol-text";
  import {
    isAreaShape,
    type NavTarget,
    type Screen,
    type ScreenObject,
    type SymbolDefinition,
    type SymbolTextValue,
  } from "./project";
  import type { TagReadings } from "./tag-presentation";
  import { labelMirror, objectTransform, readableChild } from "./rotation";
  import { compositedOpacity } from "./opacity";
  import ImagePainting from "./ImagePainting.svelte";
  import Primitive from "./Primitive.svelte";
  import TrendPainting from "./TrendPainting.svelte";
  import type { LiveTrendHost } from "./history/live-trend-state.svelte";
  import NavButtonPainting from "./NavButtonPainting.svelte";
  import PageListPainting from "./PageListPainting.svelte";
  import AlarmBadgePainting from "./AlarmBadgePainting.svelte";
  import AlarmBannerPainting from "./AlarmBannerPainting.svelte";
  import {
    navButtonDisabled,
    navButtonIsCurrent,
    type NavHistoryState,
  } from "./nav-button";
  let {
    object,
    symbols = [],
    trends = [],
    equipmentContext,
    ownerDefinition,
    screenObjects,
    images,
    readings,
    onsummary,
    onopentrend,
    hopPath,
    currentScreenId,
    preview = false,
    navHistory,
    buzzerAvailable = false,
    background,
    live,
    livePath,
    readless = false,
    screens = [],
    editing = false,
    onnavigate,
  }: {
    object: ScreenObject;
    symbols?: SymbolDefinition[];
    trends?: readonly TrendDefinition[];
    equipmentContext?: EquipmentContext;
    ownerDefinition?: SymbolDefinition;
    /** 画面直下の追従図形の配色元を探す、同じ画面の配置。 */
    screenObjects?: readonly ScreenObject[];
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    onsummary?: (value: string) => void;
    onopentrend?: (objectId: string) => void;
    /** 交差のまたぎのパス（画面直下の Polyline だけ）。 */
    hopPath?: string;
    /** 表示中の画面。画面切替ボタンの強調に使う。 */
    currentScreenId?: string;
    /** 表示確認（プレビュー）。押せない画面切替ボタンを薄く描く。 */
    preview?: boolean;
    /** 運転表示の履歴。戻る・進むのボタンを、動けるときだけ濃く描く。 */
    navHistory?: NavHistoryState;
    buzzerAvailable?: boolean;
    /** この配置を描く画面の背景色（数値の警報の色の組を選ぶ）。 */
    background?: string;
    /** トレンドの常時表示（#359 L4c・L5）。運転表示の画面の配置だけに渡す。 */
    live?: LiveTrendHost;
    /** 常時表示の配置の展開済みの path（`live` と組で渡す）。 */
    livePath?: string;
    /** 読取の無い所（編集画面）の描画。真偽・状態の表示を持つ Text は元の文言を出す（#598 D3）。 */
    readless?: boolean;
    /** 画面の一覧に出す画面の名前を引く。 */
    screens?: readonly Screen[];
    /** Editor のキャンバスで編集中。 */
    editing?: boolean;
    /** 画面の一覧のボタンを押したとき。無いときは押せない。 */
    onnavigate?: (target: NavTarget) => void;
  } = $props();
  /** 省略された、配置ごとの文言（#345）の全文。子の id → 全文。 */
  const summaries: Record<string, string> = {};
  /** 宣言の並び（同じ宣言の中は重なり順）で、同じ文言は 1 回だけ並べる。 */
  function summarize(
    definition: SymbolDefinition,
    values: Record<string, SymbolTextValue> | undefined,
    shown: ScreenObject,
    value: string,
  ) {
    const text =
      shown.shape.type === "text"
        ? shown.shape.text
        : isAreaShape(shown.shape)
          ? shown.shape.label?.text
          : undefined;
    // 省略していないとき（説明が文言そのもの）と計測中は出さない。
    summaries[shown.id] =
      value === text || value.startsWith("文字の計測中") ? "" : value;
    const order = (definition.textArguments ?? []).map(({ id }) => id);
    const rank = (child: ScreenObject) =>
      order.indexOf(textArgumentOf(child.shape) ?? "");
    onsummary?.(
      [
        ...new Set(
          definition.objects
            .filter(
              (child) =>
                summaries[child.id] && withSymbolText(child, values) !== child,
            )
            .sort((a, b) => rank(a) - rank(b) || a.order - b.order)
            .map((child) => summaries[child.id]),
        ),
      ].join("\n"),
    );
  }
  /** 画面直下・Symbol 定義の直下の配置の状態色と点滅（#310）。 */
  const ownPaint = $derived(
    ownerDefinition
      ? resolveStatePaint(object, ownerDefinition)
      : resolveScreenStatePaint(object, screenObjects, readings),
  );
</script>

{#if "width" in object && object.shape.type === "symbol"}
  {@const definition = symbols.find(
    (s) => object.shape.type === "symbol" && s.id === object.shape.symbolId,
  )!}
  <svg
    width={object.width}
    height={object.height}
    viewBox={`0 0 ${definition.width} ${definition.height}`}
    preserveAspectRatio="xMidYMid meet"
    data-symbol-id={definition.id}
    data-symbol-color-mode={object.shape.colorMode}
  >
    {#each [...definition.objects]
      .filter((object) => object.visible !== false)
      .sort((a, b) => a.order - b.order) as child (child.id)}
      <g
        data-symbol-child-id={child.id}
        transform={objectTransform(readableChild(child, object))}
        opacity={compositedOpacity(child)}
        >{#if child.shape.type === "image" && "width" in child}
          {#if images?.get(child.shape.assetId)}<ImagePainting
              image={images.get(child.shape.assetId)!}
              width={child.width}
              height={child.height}
              crop={child.shape.crop}
              fit={child.shape.fit}
            />{/if}
        {:else}
          {@const slotName =
            child.shape.type === "table"
              ? undefined
              : shapeSlotNames(child.shape)[0]}
          {@const slotDisplay =
            slotName === undefined
              ? undefined
              : resolveSymbolSlot(
                  definition,
                  slotName,
                  object.shape.equipmentId,
                  equipmentContext,
                )}
          {@const childPaint = resolveStatePaint(
            child,
            definition,
            object.shape.equipmentId,
            equipmentContext,
          )}
          {@const textValues = object.shape.textValues}
          {@const shown = withSymbolText(child, textValues)}
          <Primitive
            object={shown}
            onsummary={shown === child
              ? undefined
              : (value) => summarize(definition, textValues, shown, value)}
            labelFlip={labelMirror(child, object)}
            equipmentPropertyDisplay={child.shape.type === "text" &&
            child.shape.equipmentProperty
              ? resolveEquipmentProperty(
                  child.shape.equipmentProperty.field,
                  object.shape.equipmentId,
                  equipmentContext,
                )
              : undefined}
            stateColor={childPaint.color}
            stateColorBlink={childPaint.blink}
            {slotDisplay}
            switchSlot={child.shape.type === "switch" && slotName !== undefined
              ? symbolEquipmentSlot(
                  definition,
                  slotName,
                  object.shape.equipmentId,
                  equipmentContext,
                )
              : undefined}
            tableSlots={child.shape.type === "table"
              ? (slotName) => ({
                  display: resolveSymbolSlot(
                    definition,
                    slotName,
                    object.shape.type === "symbol"
                      ? object.shape.equipmentId
                      : undefined,
                    equipmentContext,
                  ),
                  slot: symbolEquipmentSlot(
                    definition,
                    slotName,
                    object.shape.type === "symbol"
                      ? object.shape.equipmentId
                      : undefined,
                    equipmentContext,
                  ),
                })
              : undefined}
            slotState={slotName === undefined ||
            !slotDisplay ||
            child.shape.type !== "text"
              ? undefined
              : definedSlotState(
                  symbolEquipmentSlot(
                    definition,
                    slotName,
                    object.shape.equipmentId,
                    equipmentContext,
                  ),
                  slotDisplay,
                )}
            color={object.shape.colorMode === "definition"
              ? undefined
              : object.fill}
          />{/if}</g
      >
    {/each}
  </svg>
{:else if "width" in object && object.shape.type === "trend"}
  <TrendPainting
    {live}
    path={livePath}
    onopen={onopentrend ? () => onopentrend?.(object.id) : undefined}
    width={object.width}
    height={object.height}
    definition={trends.find(
      (row) => object.shape.type === "trend" && row.id === object.shape.trendId,
    )}
  />
{:else if "width" in object && object.shape.type === "navButton"}
  <NavButtonPainting
    shape={object.shape}
    width={object.width}
    height={object.height}
    current={navButtonIsCurrent(object.shape, currentScreenId)}
    disabled={navButtonDisabled(
      object.shape,
      preview,
      navHistory,
      buzzerAvailable,
    )}
  />
{:else if "width" in object && object.shape.type === "pageList"}
  <PageListPainting
    shape={object.shape}
    width={object.width}
    height={object.height}
    {screens}
    {currentScreenId}
    {editing}
    {onnavigate}
  />
{:else if "width" in object && object.shape.type === "alarmBadge"}
  <AlarmBadgePainting
    shape={object.shape}
    width={object.width}
    height={object.height}
  />
{:else if "width" in object && object.shape.type === "alarmBanner"}
  <AlarmBannerPainting
    shape={object.shape}
    width={object.width}
    height={object.height}
  />
{:else if "width" in object && object.shape.type === "image"}
  {#if images?.get(object.shape.assetId)}
    <ImagePainting
      image={images.get(object.shape.assetId)!}
      width={object.width}
      height={object.height}
      crop={object.shape.crop}
      fit={object.shape.fit}
    />
  {/if}
{:else}<Primitive
    {object}
    {hopPath}
    {background}
    equipmentPropertyDisplay={ownerDefinition &&
    object.shape.type === "text" &&
    object.shape.equipmentProperty
      ? resolveEquipmentProperty(
          object.shape.equipmentProperty.field,
          undefined,
          undefined,
          true,
        )
      : undefined}
    {readings}
    {readless}
    tableSlots={!ownerDefinition && object.shape.type === "table"
      ? (slotName, equipmentId) =>
          resolveTableEquipmentSlot(equipmentId, slotName, equipmentContext)
      : undefined}
    {onsummary}
    stateColor={ownPaint.color}
    stateColorBlink={ownPaint.blink}
    boolColorUnavailable={ownPaint.unavailable}
  />{/if}

<style>
  svg {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
