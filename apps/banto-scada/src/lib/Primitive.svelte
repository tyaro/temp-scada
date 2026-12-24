<script lang="ts">
  import {
    cornerRadius,
    rectangleLabelInset,
    sideLineInset,
  } from "./rectangle-form";
  import {
    getDisplayLocale,
    getShapeLanguage,
  } from "./operator/shape-language";
  import {
    resolveEquipmentProperty,
    type EquipmentPropertyPresentation,
  } from "./equipment-property";
  import { slotPresentation, type SlotPresentation } from "./symbol-slots";
  import { slotStateText, type SlotStateEvaluation } from "./slot-state";
  import {
    presentScreenBool,
    presentScreenState,
    presentShapeLabel,
    readlessScreenDisplay,
  } from "./screen-bool-display";
  import { stateBlink, type StateBlink } from "./state-blink";
  import {
    BOOL_COLOR_MARK_DASH,
    BOOL_COLOR_MARK_WIDTH,
    type BoolColorUnavailable,
  } from "./bool-color-paint";
  import { patternGeometry } from "./pattern-paint";
  import { arrowHeads } from "./line-arrow";
  import { linearGradientEndpoints } from "./linear-gradient";
  import { lineDash, lineCap } from "./line-style";
  import TextPrimitive from "./TextPrimitive.svelte";
  import { alarmValueColorOf } from "./alarm-view-state.svelte";
  import { alarmTextPaint } from "./alarm-value-paint";
  import { levelFillRect, levelFromReading, levelFromSlot } from "./level";
  import MultilineTextPrimitive from "./MultilineTextPrimitive.svelte";
  import TablePrimitive from "./TablePrimitive.svelte";
  import ClockPrimitive from "./ClockPrimitive.svelte";
  import SwitchPrimitive from "./SwitchPrimitive.svelte";
  import type { EquipmentSlot } from "./equipment";
  import type { TableSlotResolver } from "./table-cell-slot";
  import { isAreaShape, type ScreenObject } from "./project";
  import { labelMirror } from "./rotation";
  import {
    POLYGON_MITER_LIMIT,
    polygonLocalPoints,
    polygonPointsAttribute,
  } from "./polygon";
  import {
    formatSlotText,
    presentNumeric,
    type TagReadings,
  } from "./tag-presentation";
  let {
    object,
    color,
    readings,
    slotDisplay,
    slotState,
    tableSlots,
    switchSlot,
    equipmentPropertyDisplay,
    stateColor,
    stateColorBlink,
    boolColorUnavailable,
    onsummary,
    hopPath,
    labelFlip,
    background = "#0b1220",
    readless = false,
  }: {
    object: ScreenObject;
    color?: string;
    readings?: TagReadings;
    slotDisplay?: SlotPresentation;
    /** Defined state of the slot; a known state replaces the raw value text. */
    slotState?: SlotStateEvaluation;
    /** Symbol 定義内の表のセルが結合した slot の読取。 */
    tableSlots?: TableSlotResolver;
    /** 切替スイッチが指す、配置の機器の種別の slot（#312 W2a）。 */
    switchSlot?: EquipmentSlot;
    equipmentPropertyDisplay?: EquipmentPropertyPresentation;
    /**
     * Resolved state color (`resolveStateColor`); it overrides the normal
     * color, and undefined keeps the normal color.
     */
    stateColor?: string;
    /** 状態色の点滅（`resolveStatePaint` の `blink`、#310）。`stateColor` と組で渡す。 */
    stateColorBlink?: StateBlink;
    /** 図形・線の bit の色が取得不能のときの印（#343）。面は外周の破線、線は線の破線。 */
    boolColorUnavailable?: BoolColorUnavailable;
    onsummary?: (description: string) => void;
    /** 交差のまたぎを含む Polyline のパス（ローカル座標）。あれば polyline の代わりに描く。 */
    hopPath?: string;
    /**
     * 面の図形の文字（`label`）で鏡を打ち消す軸（`labelMirror`）。Symbol の子は親の反転を
     * 合わせて渡す。省略時は自身の反転だけ（画面の直下・Symbol の縮小図）。
     */
    labelFlip?: { flipX: boolean; flipY: boolean };
    /** この配置を描く画面の背景色。数値の警報の色（`alarmColor`）の組を選ぶ。 */
    background?: string;
    /**
     * 読取の無い所（編集画面の本体・ミニマップ）の描画。真偽・状態の表示を持つ Text は
     * 読取の値の代わりに元の文言を `unknownColor` で出す（#598 D3 の C）。
     */
    readless?: boolean;
  } = $props();
  const gradientId = $props.id();
  const fill = $derived(
    isAreaShape(object.shape) ? object.shape.paint.fill : null,
  );
  const gradient = $derived(
    fill?.paint.type === "linearGradient" ? fill.paint : null,
  );
  const pattern = $derived(fill?.paint.type === "pattern" ? fill.paint : null);
  const radial = $derived(
    fill?.paint.type === "radialGradient" ? fill.paint : null,
  );
  const patternPath = $derived(
    pattern ? patternGeometry(pattern.kind, pattern.spacing, pattern.size) : "",
  );
  const endpoints = $derived(
    gradient && "width" in object
      ? linearGradientEndpoints(object.width, object.height, gradient.angle)
      : null,
  );
  const fillColor = $derived(
    !fill?.enabled
      ? "none"
      : gradient || radial || pattern
        ? `url(#${gradientId})`
        : fill?.paint.type === "solid"
          ? (stateColor ?? color ?? fill.paint.color)
          : "none",
  );
  const fillAlpha = $derived(
    fill?.paint.type === "solid" ? fill.paint.alpha : undefined,
  );
  const binding = $derived(
    object.shape.type === "text" ? object.shape.binding : undefined,
  );
  const slotBinding = $derived(
    object.shape.type === "text" ? object.shape.slotBinding : undefined,
  );
  const metadata = $derived(
    object.shape.type === "text" && object.shape.equipmentProperty
      ? (equipmentPropertyDisplay ??
          resolveEquipmentProperty(object.shape.equipmentProperty.field))
      : undefined,
  );
  const bound = $derived(!!binding || !!slotBinding);
  const format = $derived(
    object.shape.type === "text" ? object.shape.format : undefined,
  );
  const presentation = $derived.by(() => {
    if (!slotBinding)
      return presentNumeric(
        binding ? readings?.get(binding.externalName) : undefined,
        format,
      );
    const display = slotDisplay ?? slotPresentation("unbound");
    return { ...display, text: formatSlotText(display, format) };
  });
  /**
   * The defined state replaces the reading when it is known, or when a Good
   * reading cannot be a state (e.g. a fractional word reads as invalid).
   * Other unknown readings keep their own text and reason.
   */
  const readlessDisplay = $derived(
    readless ? readlessScreenDisplay(object.shape) : undefined,
  );
  /** 画面直下の Text の真偽（`boolDisplay`）・状態（`stateDisplay`、#598）の表示。 */
  const screenDisplay = $derived.by(() => {
    if (object.shape.type !== "text" || !binding || readlessDisplay)
      return undefined;
    const reading = readings?.get(binding.externalName);
    if (object.shape.boolDisplay)
      return presentScreenBool(object.shape.boolDisplay, reading);
    if (object.shape.stateDisplay)
      return presentScreenState(object.shape.stateDisplay, reading);
    return undefined;
  });
  const definedState = $derived(
    screenDisplay
      ? screenDisplay.evaluation
      : slotBinding &&
          slotState &&
          (slotState.state === "known" || presentation.state === "good")
        ? slotState
        : undefined,
  );
  const level = $derived.by(() => {
    if (object.shape.type !== "level") return undefined;
    const shape = object.shape;
    return shape.slotBinding
      ? levelFromSlot(shape, slotDisplay ?? slotPresentation("unbound"))
      : levelFromReading(
          shape,
          shape.binding ? readings?.get(shape.binding.externalName) : undefined,
        );
  });
  /** 数値の警報の色。仕様: docs/design/graphics/alarm-value-color.md */
  // 警報の状態の文は、運転表示の中ではその言語、編集の画面では日本語。
  const displayLocale = getDisplayLocale();
  const alarmPaint = $derived.by(() => {
    if (object.shape.type !== "text" || !object.shape.alarmColor || !binding)
      return undefined;
    const value = alarmValueColorOf(
      object.shape.alarmColor.alarmId,
      displayLocale?.() ?? "ja",
    );
    return value ? alarmTextPaint(value, background) : undefined;
  });
  const textColor = $derived(
    stateColor ??
      readlessDisplay?.color ??
      screenDisplay?.color ??
      color ??
      object.fill!,
  );
  const lineColor = $derived(stateColor ?? color ?? object.fill!);
  /** 状態色に従う図形・線の点滅。追従していないときは点滅しない。 */
  const followerBlink = $derived(
    stateColor === undefined ? undefined : stateColorBlink,
  );
  /** 状態の文字の点滅。表示している既知の状態が点滅を持つとき。 */
  const textBlink = $derived(
    stateColorBlink ??
      screenDisplay?.blink ??
      (definedState?.state === "known" ? definedState.blink : undefined),
  );
  const shape = $derived("width" in object ? null : object.shape);
  /**
   * 面の図形の文字（#305）。文字の領域は矩形・多角形は枠、楕円は内接矩形。中心は枠の中心。
   * 色は `label.color`（単色モード・状態色でも変えない）。文字の状態表示（#598 S3）があれば、
   * 解決した文言・色・点滅（`presentShapeLabel`、読取の無い所は元の文言と取得不能の色）。
   */
  const shapeLanguage = getShapeLanguage();
  const textLang = $derived(
    definedState?.state === "known"
      ? shapeLanguage?.(definedState.textTranslations)
      : object.shape.type === "text" &&
          !object.shape.binding &&
          !object.shape.slotBinding &&
          !object.shape.equipmentProperty
        ? shapeLanguage?.(object.shape.textTranslations)
        : undefined,
  );
  const labelLayout = $derived.by(() => {
    if (!("width" in object) || !isAreaShape(object.shape)) return undefined;
    const label = object.shape.label;
    if (!label) return undefined;
    const ellipse = object.shape.type === "ellipse";
    const width = ellipse
      ? object.width / Math.SQRT2
      : object.width - rectangleLabelInset(object) * 2;
    const height = ellipse ? object.height / Math.SQRT2 : object.height;
    const mirror = labelFlip ?? labelMirror(object);
    const sx = mirror.flipX ? -1 : 1;
    const sy = mirror.flipY ? -1 : 1;
    const ex = object.width / 2;
    const ey = object.height / 2;
    return {
      label,
      shown: presentShapeLabel(label, readings, readless),
      width,
      height,
      transform: `${sx === 1 && sy === 1 ? "" : `matrix(${sx} 0 0 ${sy} ${(1 - sx) * ex} ${(1 - sy) * ey}) `}translate(${(object.width - width) / 2} ${(object.height - height) / 2})`,
    };
  });
</script>

{#if gradient && endpoints}
  <defs
    ><linearGradient
      id={gradientId}
      gradientUnits="userSpaceOnUse"
      {...endpoints}
    >
      <stop
        offset="0%"
        stop-color={color ?? gradient.start.color}
        stop-opacity={gradient.start.alpha}
      />
      <stop
        offset="100%"
        stop-color={color ?? gradient.end.color}
        stop-opacity={gradient.end.alpha}
      />
    </linearGradient></defs
  >
{/if}
{#if radial}
  <defs
    ><radialGradient
      id={gradientId}
      gradientUnits="objectBoundingBox"
      cx={radial.center.x}
      cy={radial.center.y}
      r={radial.radius}
      fx={radial.center.x}
      fy={radial.center.y}
      spreadMethod="pad"
    >
      <stop
        offset="0%"
        stop-color={color ?? radial.start.color}
        stop-opacity={radial.start.alpha}
      />
      <stop
        offset="100%"
        stop-color={color ?? radial.end.color}
        stop-opacity={radial.end.alpha}
      />
    </radialGradient></defs
  >
{/if}
{#if pattern}
  <defs
    ><pattern
      id={gradientId}
      patternUnits="userSpaceOnUse"
      patternContentUnits="userSpaceOnUse"
      width={pattern.spacing}
      height={pattern.spacing}
      patternTransform={`rotate(${pattern.angle})`}
    >
      {#if pattern.background}<rect
          width={pattern.spacing}
          height={pattern.spacing}
          fill={color ?? pattern.background.color}
          fill-opacity={pattern.background.alpha}
        />{/if}
      <path
        d={patternPath}
        fill={color ?? pattern.foreground.color}
        fill-opacity={pattern.foreground.alpha}
        fill-rule="nonzero"
      />
    </pattern></defs
  >
{/if}
{#if "width" in object}
  {#if object.shape.type === "rectangle"}<rect
      width={object.width}
      height={object.height}
      rx={cornerRadius(object) || undefined}
      fill={fillColor}
      {@attach stateBlink("fill", fillColor, followerBlink)}
      stroke={object.shape.paint.stroke
        ? (color ?? object.shape.paint.stroke.color)
        : "none"}
      fill-opacity={fillAlpha}
      stroke-opacity={object.shape.paint.stroke?.alpha}
      stroke-width={object.shape.paint.stroke?.width}
      stroke-dasharray={lineDash(
        object.shape.paint.stroke?.lineStyle,
        object.shape.paint.stroke?.width ?? 1,
      )}
      stroke-linecap={lineCap(object.shape.paint.stroke?.lineStyle)}
    />
    {@const side = sideLineInset(object)}
    {#if side && object.shape.paint.stroke}<path
        data-side-lines
        d={`M${side} 0V${object.height}M${object.width - side} 0V${object.height}`}
        fill="none"
        stroke={color ?? object.shape.paint.stroke.color}
        stroke-opacity={object.shape.paint.stroke.alpha}
        stroke-width={object.shape.paint.stroke.width}
        stroke-dasharray={lineDash(
          object.shape.paint.stroke.lineStyle,
          object.shape.paint.stroke.width,
        )}
        stroke-linecap={lineCap(object.shape.paint.stroke.lineStyle)}
      />{/if}
  {:else if object.shape.type === "ellipse"}<ellipse
      cx={object.width / 2}
      cy={object.height / 2}
      rx={object.width / 2}
      ry={object.height / 2}
      fill={fillColor}
      {@attach stateBlink("fill", fillColor, followerBlink)}
      stroke={object.shape.paint.stroke
        ? (color ?? object.shape.paint.stroke.color)
        : "none"}
      fill-opacity={fillAlpha}
      stroke-opacity={object.shape.paint.stroke?.alpha}
      stroke-width={object.shape.paint.stroke?.width}
      stroke-dasharray={lineDash(
        object.shape.paint.stroke?.lineStyle,
        object.shape.paint.stroke?.width ?? 1,
      )}
      stroke-linecap={lineCap(object.shape.paint.stroke?.lineStyle)}
    />
  {:else if object.shape.type === "polygon"}<polygon
      points={polygonPointsAttribute(
        polygonLocalPoints({ ...object, shape: object.shape }),
      )}
      fill={fillColor}
      {@attach stateBlink("fill", fillColor, followerBlink)}
      stroke={object.shape.paint.stroke
        ? (color ?? object.shape.paint.stroke.color)
        : "none"}
      fill-opacity={fillAlpha}
      fill-rule="nonzero"
      stroke-opacity={object.shape.paint.stroke?.alpha}
      stroke-width={object.shape.paint.stroke?.width}
      stroke-dasharray={lineDash(
        object.shape.paint.stroke?.lineStyle,
        object.shape.paint.stroke?.width ?? 1,
      )}
      stroke-linecap={lineCap(object.shape.paint.stroke?.lineStyle)}
      stroke-linejoin="miter"
      stroke-miterlimit={String(POLYGON_MITER_LIMIT)}
    />
  {:else if object.shape.type === "text"}
    {#if (!bound || readlessDisplay) && !metadata && (object.shape.text.includes("\n") || (object.shape.style.wrap === "word" && object.shape.text.length > 0))}
      <MultilineTextPrimitive
        lang={textLang}
        text={object.shape.text}
        width={object.width}
        height={object.height}
        style={object.shape.style}
        color={textColor}
        {onsummary}
      />
    {:else}<TextPrimitive
        lang={textLang}
        text={metadata
          ? metadata.text
          : readlessDisplay
            ? readlessDisplay.text
            : bound
              ? definedState
                ? slotStateText(definedState)
                : presentation.text
              : object.shape.text}
        equipmentProperty={metadata}
        width={object.width}
        height={object.height}
        style={object.shape.style}
        color={textColor}
        blink={textBlink}
        alarm={alarmPaint}
        numeric={bound && !readlessDisplay}
        tagName={slotBinding?.slotName ?? binding?.externalName}
        tagState={readlessDisplay
          ? undefined
          : bound
            ? definedState?.state === "unknown"
              ? definedState.reason
              : presentation.state
            : undefined}
        tagLabel={readlessDisplay
          ? "読取なし（編集画面は元の文言）"
          : bound
            ? definedState?.state === "known" && definedState.none
              ? "未割付（なしとして表示）"
              : definedState?.state === "unknown"
                ? slotPresentation(definedState.reason).label
                : presentation.label
            : undefined}
        provenance={readlessDisplay
          ? undefined
          : slotBinding
            ? slotDisplay?.provenance
            : presentation.provenance}
        tagDetail={slotBinding ? slotDisplay?.reason : undefined}
        {onsummary}
      />{/if}
  {:else if object.shape.type === "clock"}<ClockPrimitive
      shape={object.shape}
      width={object.width}
      height={object.height}
      color={textColor}
    />
  {:else if object.shape.type === "switch"}<SwitchPrimitive
      shape={object.shape}
      width={object.width}
      height={object.height}
      slot={switchSlot}
      display={slotDisplay}
    />
  {:else if object.shape.type === "table"}<TablePrimitive
      shape={object.shape}
      width={object.width}
      height={object.height}
      textColor={object.fill!}
      {color}
      textAlpha={object.colorAlpha}
      {readings}
      slots={tableSlots}
    />
  {:else if object.shape.type === "level" && level}
    {@const width = object.width}
    {@const height = object.height}
    {@const up = object.shape.direction === "up"}
    {@const marker = level.state === "unavailable" ? "#9ca3af" : "#f59e0b"}
    <g data-level-state={level.state}
      ><title
        >液位 · {object.shape.slotBinding?.slotName ??
          object.shape.binding?.externalName ??
          "未割当"} · {level.description}</title
      >
      {#if object.shape.background}<rect
          {width}
          {height}
          fill={object.shape.background}
        />{/if}
      {#if level.fraction !== undefined}
        <rect
          data-level-fill
          {...levelFillRect(
            width,
            height,
            object.shape.direction,
            level.fraction,
          )}
          fill={color ?? object.fill}
          fill-opacity={object.colorAlpha ?? 1}
        />
      {:else}
        <rect
          data-level-marker
          x="0.5"
          y="0.5"
          width={Math.max(0, width - 1)}
          height={Math.max(0, height - 1)}
          fill="none"
          stroke={marker}
          stroke-dasharray={level.state === "unavailable" ? "4 3" : undefined}
        />
        {#if level.state !== "unavailable"}
          {@const size = Math.max(4, Math.min(width, height) * 0.3)}
          {@const high = level.state === "high"}
          <polygon
            fill={marker}
            points={up
              ? high
                ? `${width / 2},0 ${width / 2 - size / 2},${size} ${width / 2 + size / 2},${size}`
                : `${width / 2},${height} ${width / 2 - size / 2},${height - size} ${width / 2 + size / 2},${height - size}`
              : high
                ? `${width},${height / 2} ${width - size},${height / 2 - size / 2} ${width - size},${height / 2 + size / 2}`
                : `0,${height / 2} ${size},${height / 2 - size / 2} ${size},${height / 2 + size / 2}`}
          />{/if}
      {/if}
    </g>{/if}
  {#if boolColorUnavailable && isAreaShape(object.shape)}
    {@const markProps = {
      "data-bool-color-unknown": "",
      fill: "none",
      stroke: boolColorUnavailable.markColor,
      "stroke-width": BOOL_COLOR_MARK_WIDTH,
      "stroke-dasharray": BOOL_COLOR_MARK_DASH,
      "pointer-events": "none",
    }}
    {#if object.shape.type === "rectangle"}<rect
        {...markProps}
        width={object.width}
        height={object.height}
        rx={cornerRadius(object) || undefined}
      />
    {:else if object.shape.type === "ellipse"}<ellipse
        {...markProps}
        cx={object.width / 2}
        cy={object.height / 2}
        rx={object.width / 2}
        ry={object.height / 2}
      />
    {:else if object.shape.type === "polygon"}<polygon
        {...markProps}
        points={polygonPointsAttribute(
          polygonLocalPoints({ ...object, shape: object.shape }),
        )}
        stroke-linejoin="miter"
      />{/if}
  {/if}
  {#if labelLayout}<g
      data-shape-label
      transform={labelLayout.transform}
      style="pointer-events:none"
      data-label-unavailable={labelLayout.shown.unavailable === undefined
        ? undefined
        : ""}
      ><MultilineTextPrimitive
        lang={labelLayout.label.binding
          ? !readless && !labelLayout.shown.unavailable
            ? shapeLanguage?.(labelLayout.shown.textTranslations)
            : undefined
          : shapeLanguage?.(labelLayout.label.textTranslations)}
        text={labelLayout.shown.text}
        width={labelLayout.width}
        height={labelLayout.height}
        style={labelLayout.label.style}
        color={labelLayout.shown.color}
        blink={labelLayout.shown.blink}
        {onsummary}
      /></g
    >{/if}
{:else if shape && hopPath}
  <!-- 交差のまたぎ（line-hop.ts）。保存の points は変えず、描画だけ直線＋半円の弧にする。 -->
  <path
    data-line-hop={object.id}
    d={hopPath}
    stroke={lineColor}
    {@attach stateBlink("stroke", lineColor, followerBlink)}
    stroke-width={shape.strokeWidth}
    stroke-linejoin="round"
    stroke-linecap={boolColorUnavailable ? "butt" : lineCap(shape.lineStyle)}
    data-bool-color-unknown={boolColorUnavailable ? "" : undefined}
    stroke-dasharray={boolColorUnavailable
      ? BOOL_COLOR_MARK_DASH
      : lineDash(shape.lineStyle, shape.strokeWidth)}
    fill="none"
  />
  {#each arrowHeads(shape) as points}<polygon
      {points}
      fill={lineColor}
      {@attach stateBlink("fill", lineColor, followerBlink)}
    />{/each}
{:else if shape}
  <polyline
    points={shape.points.map((p) => `${p.x},${p.y}`).join(" ")}
    stroke={lineColor}
    {@attach stateBlink("stroke", lineColor, followerBlink)}
    stroke-width={shape.strokeWidth}
    stroke-linejoin="round"
    stroke-linecap={boolColorUnavailable ? "butt" : lineCap(shape.lineStyle)}
    data-bool-color-unknown={boolColorUnavailable ? "" : undefined}
    stroke-dasharray={boolColorUnavailable
      ? BOOL_COLOR_MARK_DASH
      : lineDash(shape.lineStyle, shape.strokeWidth)}
    fill="none"
  />
  <!-- 往復する配管では始点・終点の矢印が同じ座標になるので、座標をキーにしない。 -->
  {#each arrowHeads(shape) as points}<polygon
      {points}
      fill={lineColor}
      {@attach stateBlink("fill", lineColor, followerBlink)}
    />{/each}
{/if}
