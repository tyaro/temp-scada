import { validateEventLists } from "./event-list";
import { validatePageLists } from "./page-list";
import { validateOperatorFrame } from "./operator-frame";
import {
  expandScreenTemplates,
  locateTemplateError,
  type ScreenTemplate,
} from "./screen-template";
import { validateAlarms, type AlarmSettings } from "./alarms";
import { validateAutomations, type Automation } from "./automations";
import { validateConnections, type LineConnections } from "./connections";
import { imageAssetReferences } from "./asset-references";
import { normalizeProjectText } from "./text-content";
import { validateStateColors } from "./state-color";
import { validateBoolColors } from "./bool-color";
import { validateSymbolSlots } from "./symbol-slots";
import { validateSymbolTexts } from "./symbol-text";
import { validateLevelShape } from "./level";
import { validateTableShape } from "./table";
import { validateClockShape } from "./clock-format";
import { validateAlarmBadges } from "./alarm-badge";
import { validateAlarmColors } from "./alarm-references";
import type { AlarmLimitKey } from "./alarms";
import {
  validateEquipment,
  type EquipmentType,
  type SlotStateDisplay,
  type SlotStateLabel,
  type SymbolReadSlot,
  type EquipmentInstance,
} from "./equipment";
import { validateGroups } from "./geometric-groups";
import { validateScreenTextDisplays } from "./screen-bool-display";
import { projectScreenReferences } from "./screen-references";
import { patternGeometry, type PatternKind } from "./pattern-paint";
import { linearGradientEndpoints } from "./linear-gradient";
import type { ImageFit } from "./image-fit";
import { imageCropViewBox, type ImageCrop } from "./image-crop";
import type { ImageMetadata } from "./image-assets";
import { rotatedBounds, rotationPivot } from "./rotation";
import { arrowHeadPoints, arrowSize } from "./line-arrow";
import { polygonLocalPoints, polygonStrokeBounds } from "./polygon";
import type { ValidateFunction } from "ajv";
import schema from "../../../../crates/scada-model/schema/project.schema.json";
import {
  validateLegacyProject as legacy,
  validateProject as generatedValidate,
} from "./generated/validators/project.js";
import {
  validateRecordingPlan,
  type DesiredRecordingPlan,
} from "./recording-plan";
import {
  validateTrendDefinitions,
  type TrendDefinition,
} from "./trend-definitions";
export interface Point {
  x: number;
  y: number;
}
interface BaseObject {
  opacity?: number;
  colorAlpha?: number;
  rotation: number;
  /** Mirror around the rotation pivot before rotating; saved only when true. Not for text/trend. */
  flipX?: boolean;
  flipY?: boolean;
  folderId?: string;
  name?: string;
  locked?: boolean;
  visible?: boolean;
  id: string;
  order: number;
  x: number;
  y: number;
  fill?: string;
}
export interface StateColor {
  textId: string;
}
/** bit のタグを直接見る図形・線の、真・偽の 1 つ分の色（#343）。点滅の規則は #310 の状態の行と同じ。 */
export interface BoolColorState {
  color: string;
  blink?: true;
  blinkColor?: string;
}
/**
 * 図形・線が bit のタグを直接見て色を替える（#343）。`shape.binding` と一緒に持ち、
 * `stateColor` とは同時に持てない。`unknownColor` は Good な bool 以外の読みの色。
 */
export interface BoolColor {
  true: BoolColorState;
  false: BoolColorState;
  unknownColor: string;
}
/**
 * A slot-bound Text follows the state colors of its equipment-type slot
 * definition. Only the color for an unknown state is stored here.
 */
export interface StateTextColors {
  unknownColor: string;
}
/**
 * A screen-level Text bound to a bit tag shows the bool as these labels. The
 * form of `true` / `false` follows an equipment-type bool slot's `boolDisplay`;
 * `unknownColor` is used for every reading that is not a Good bool.
 */
export interface TextBoolDisplay {
  true: SlotStateLabel;
  false: SlotStateLabel;
  unknownColor: string;
}
/**
 * A screen-level Text bound to a tag shows the tag's integer state (or bits) as
 * the matching row's text and color. Rows and `otherwise` have the form of an
 * equipment-type state slot's `stateDisplay`; `unknownColor` is used for every
 * reading that is not a Good integer (#598, docs/design/graphics/state-text.md).
 */
export interface TextStateDisplay extends SlotStateDisplay {
  unknownColor: string;
}
export interface TagBinding {
  externalName: string;
}
/**
 * How a tag- or slot-bound Text shows a Good number. `decimals` rounds to a
 * fixed number of digits; `unit` is appended after a space. Unavailable
 * readings never show the unit.
 */
export interface NumericFormat {
  decimals?: number;
  unit?: string;
}
export type LineStyle = "solid" | "dashed" | "dotted";
export interface PaintColor {
  color: string;
  alpha: number;
}
export type FillPaint =
  | ({ type: "solid" } & PaintColor)
  | {
      type: "linearGradient";
      angle: number;
      start: PaintColor;
      end: PaintColor;
    }
  | {
      type: "radialGradient";
      center: Point;
      radius: number;
      start: PaintColor;
      end: PaintColor;
    }
  | {
      type: "pattern";
      kind: PatternKind;
      spacing: number;
      size: number;
      angle: number;
      foreground: PaintColor;
      background: PaintColor | null;
    };
export interface ShapePaint {
  fill: { enabled: boolean; paint: FillPaint };
  stroke: {
    color: string;
    width: number;
    lineStyle?: LineStyle;
    alpha?: number;
  } | null;
}
export interface TextStyle {
  wrap?: "none" | "word";
  fontSize: number;
  fontWeight: "normal" | "bold";
  align: "left" | "center" | "right";
}
/**
 * 面の図形（矩形・楕円・多角形）の中の文字（#305）。text は改行の正規化の後で 1〜1000 文字・LF。
 * 画面切替ボタンの `shape.label`（文字列）とは別の型。
 */
export interface ShapeLabel {
  textTranslations?: ProjectTranslations;
  text: string;
  style: TextStyle;
  color: string;
  /**
   * 文字の状態表示のタグ（#598 D1=B、図形の塗りの `binding` とは別）。`boolDisplay` か
   * `stateDisplay` のどちらか一方と両方あるか両方ないか。画面直下の図形だけ（D2=A）。
   */
  binding?: TagBinding;
  /** 真偽で文言と色を替える（#598）。`text`・`color` は読取の無い所と表示を外したときに使う。 */
  boolDisplay?: TextBoolDisplay;
  /** 状態（整数・bit）で文言と色を替える（#598）。`boolDisplay` とは一緒に持てない。 */
  stateDisplay?: TextStateDisplay;
  /** 配置ごとの文言（#345）。Symbol 定義の中だけ。`binding` とは一緒に持てない。 */
  textArgument?: TextArgumentReference;
}
/** 定義の中の文字から、「配置ごとの文言」の宣言を指す（#345）。 */
export interface TextArgumentReference {
  argumentId: string;
}
/** 「配置ごとの文言」の宣言（#345）。id は定義の中だけで一意。 */
export interface SymbolTextArgument {
  id: string;
  name: string;
}
/** 配置に入れた文言（#345）。空の `text` は「文字を出さない」で、訳を持たない。 */
export interface SymbolTextValue {
  text: string;
  textTranslations?: ProjectTranslations;
}
export type EquipmentPropertyField = "code" | "name" | "typeName";
/**
 * A bar filled in proportion to a number between `min` and `max`. The fill
 * color is the placement's `fill`; `background` paints the empty part.
 */
export interface LevelShape {
  type: "level";
  direction: "up" | "right";
  min: number;
  max: number;
  background?: string;
  binding?: TagBinding;
  slotBinding?: { slotName: string };
}
/** A table cell: fixed text with an optional fill and text color. */
export interface TableCell {
  text: string;
  fill?: string;
  color?: string;
  /**
   * The tag the cell reads (screen tables only). A bound cell shows the
   * reading with `format` instead of `text`.
   */
  binding?: TagBinding;
  /**
   * The declared read slot the cell shows (tables inside a Symbol definition
   * only; never together with `binding`). Shown like a slot-bound Text.
   */
  slotBinding?: { slotName: string };
  /**
   * The equipment slot the cell shows (screen tables only; never together
   * with `binding`, `slotBinding` or `boolDisplay`). Shown like a slot-bound
   * cell. Spec: docs/design/runtime/screen-write-entry.md §4.3 (#312 W3a)
   */
  equipmentSlot?: { equipmentId: string; slotName: string };
  /** State text colors (a cell bound to a bool or state slot only). */
  stateColors?: StateTextColors;
  /** Numeric format; requires `binding`, `slotBinding` or `equipmentSlot`. */
  format?: NumericFormat;
  /**
   * The bound tag shown as a bool (screen tables only; requires `binding`,
   * never together with `format`). Same form as a screen Text's `boolDisplay`.
   */
  boolDisplay?: TextBoolDisplay;
  /**
   * Where the state color goes: the text (absent or `"text"`) or the cell
   * fill (`"fill"`). Only on a cell with `boolDisplay` or `stateColors`.
   */
  stateTarget?: "text" | "fill";
  /**
   * `"write"`: pressing this cell writes the slot's setpoint in place (W1a;
   * requires `slotBinding` or `equipmentSlot`). Whether the slot has `write` is decided per
   * placement at runtime. Spec: docs/design/runtime/screen-write-entry.md §4.1
   */
  press?: "write";
}
/**
 * A grid of fixed-text cells. `columns` and `rows` are relative weights that
 * divide the placement's width and height; `cells` is rows x columns. The
 * text color is the placement's `fill` unless a cell has its own `color`.
 */
export interface TableShape {
  type: "table";
  columns: number[];
  rows: number[];
  cells: TableCell[][];
  style: Pick<TextStyle, "fontSize" | "fontWeight" | "align">;
  border?: { color: string; width: number };
  background?: string;
  /**
   * 行を選ぶチェックの列（画面直下の表だけ、`actions` と組）。その列のセルは値を
   * 持たず、選べる行（`equipmentSlot` のセルのある行）ではチェックを描く。
   * 仕様: docs/design/runtime/screen-write-entry.md §6（#312 W4a）
   */
  select?: { column: number };
  /** 表の下に並ぶ一括の操作（1〜4 個、`select` と組）。 */
  actions?: TableAction[];
}
/**
 * 一括の操作: 選んだ各行の機器の slot `slotName` に `write.buttons[buttonIndex]`
 * を書く。slot・ボタンが行の機器の種別にあるかは host が行ごとに確かめる。
 */
export interface TableAction {
  label: string;
  slotName: string;
  buttonIndex: number;
}
/** 画面切替ボタンの行き先。仕様: docs/design/graphics/nav-button.md */
export type NavTarget =
  | { kind: "screen"; screenId: string }
  | { kind: "back" }
  | { kind: "forward" }
  | { kind: "alarmList" }
  | { kind: "operationList" }
  | { kind: "silenceBuzzer" }
  | { kind: "print" }
  /** ひな形の表の次・前の行のページ（#536 T4）。展開が `screen` に置き換える。 */
  | { kind: "nextPage" }
  | { kind: "previousPage" };
/**
 * 画面切替ボタン。画面の直下にだけ置ける（Symbol 定義には置かない）。
 * `target` が無いボタンは「行き先未設定」で、押しても何もしない。
 */
export interface NavButtonShape {
  type: "navButton";
  target?: NavTarget;
  label: string;
  fontSize: number;
  fill: string;
  textColor: string;
  /** 行き先が表示中の画面のときの塗り。無いときは `fill`。 */
  currentFill?: string;
  /** 行き先が表示中の画面のときの文字色。無いときは `textColor`。 */
  currentTextColor?: string;
}
/**
 * 画面の一覧。並べた画面へ移るボタンを、枠の中に `columns` 列で敷き詰める。ひな形の画面を
 * 並べると、展開が行のページに置き換える。画面の直下にだけ置ける。
 * 仕様: docs/design/graphics/page-list.md
 */
export interface PageListShape {
  type: "pageList";
  screenIds: string[];
  columns: number;
  gap: number;
  fontSize: number;
  fill: string;
  textColor: string;
  /** 表示中の画面のボタンの塗り。無いときは `fill`。 */
  currentFill?: string;
  /** 表示中の画面のボタンの文字色。無いときは `textColor`。 */
  currentTextColor?: string;
}
/** What a clock shows: the date, the time of day, or both. */
export type ClockFormat = "date" | "time" | "dateTime";
/**
 * The terminal's current date and time as text. The text color is the
 * placement's `fill`. `seconds` is stored only when true and applies to the
 * time part.
 */
export interface ClockShape {
  type: "clock";
  format: ClockFormat;
  seconds?: true;
  style: Pick<TextStyle, "fontSize" | "fontWeight" | "align">;
}
/**
 * 切替スイッチ（#312 W2a）。Symbol 定義の中だけに置け、`slotBinding` の bool・state
 * の slot を指す。並べるボタンと見出しは配置の機器の種別の同じ名前の slot の
 * `write.buttons` から取り、色はテーマに従う（Project に色を持たない）。
 * 仕様: docs/design/runtime/screen-write-entry.md §4.2
 */
export interface SwitchShape {
  type: "switch";
  slotBinding: { slotName: string };
  direction: "row" | "column";
  style: Pick<TextStyle, "fontSize" | "fontWeight">;
}
/**
 * 警報の小札。画面の直下にだけ置ける（Symbol 定義には置かない）。色は状態ごとに部品で固定し、
 * Project には持たない。しきい値の定義なら `limit` が必須、bit の定義なら無し。
 * 仕様: docs/design/graphics/alarm-badge.md
 */
export interface AlarmBadgeShape {
  type: "alarmBadge";
  alarmId: string;
  limit?: AlarmLimitKey;
  text: string;
  style: Pick<TextStyle, "fontSize" | "fontWeight">;
}
/**
 * 最新の警報の帯。画面の直下にだけ置ける（Symbol 定義には置かない）。指す定義は無く、
 * 監視中の全 condition から 1 件を選んで出す。色は部品で固定し、Project には持たない。
 * 仕様: docs/design/graphics/alarm-banner.md
 */
export interface AlarmBannerShape {
  type: "alarmBanner";
  style: Pick<TextStyle, "fontSize" | "fontWeight">;
}
/** 今出ている警報の列。`state` と `name` は外せない。 */
export type AlarmCurrentColumn =
  "state" | "severity" | "time" | "name" | "limit" | "message" | "unavailable";
/** 警報の履歴の列。`time`・`kind`・`name` は外せない。 */
export type AlarmHistoryColumn =
  | "time"
  | "kind"
  | "alarmId"
  | "name"
  | "limit"
  | "judgedLimit"
  | "value"
  | "sourceTime"
  | "message"
  | "note";
/** 操作履歴の列。`time`・`equipment`・`operation`・`outcome` は外せない。 */
export type OperationHistoryColumn =
  | "time"
  | "user"
  | "terminal"
  | "equipment"
  | "operation"
  | "value"
  | "outcome"
  | "reason"
  | "repeat"
  | "duration"
  | "auditId";
export type EventListColumn =
  AlarmCurrentColumn | AlarmHistoryColumn | OperationHistoryColumn;
export type EventListSource = EventListShape["source"];
/**
 * 警報の一覧（`source` で、今出ている警報・警報の履歴・操作履歴から選ぶ）。画面の直下にだけ置ける（Symbol 定義には置かない）。行はアラーム一覧の窓と
 * 同じで、色は部品で固定し、Project には持たない。
 * 仕様: docs/design/graphics/event-list-part.md
 */
export type EventListShape =
  AlarmCurrentShape | AlarmHistoryShape | OperationHistoryShape;
export interface AlarmCurrentShape extends EventListBase {
  source: "alarmCurrent";
  /** 選んだ警報を ACK できる。無ければ見るだけ。 */
  ack?: true;
  /** 出す警報の表（`alarms.tables` の id）。無ければすべての警報。 */
  table?: string;
  columns: AlarmCurrentColumn[];
}
export interface AlarmHistoryShape extends EventListBase {
  source: "alarmHistory";
  /** 出す警報の表（`alarms.tables` の id）。無ければすべての警報。 */
  table?: string;
  columns: AlarmHistoryColumn[];
}
export interface OperationHistoryShape extends EventListBase {
  source: "operationHistory";
  columns: OperationHistoryColumn[];
}
interface EventListBase {
  type: "eventList";
  /** 見出し。無いか空なら、既定の見出しを表示の言語で出す。 */
  title?: { text: string; textTranslations?: ProjectTranslations };
  style: Pick<TextStyle, "fontSize">;
}
/**
 * 矩形の形（Issue #344）。省くと角のある矩形。`rounded` は角の丸み（短い辺に対する割合。
 * 0.5 で端が半円の端子）、`sideLines` は両脇の縦線（枠の左右からの距離、画面の単位）。
 */
export type RectangleForm =
  { type: "rounded"; ratio: number } | { type: "sideLines"; inset: number };
export type SymbolColorMode = "monochrome" | "definition";
export interface LayoutObject extends BaseObject {
  width: number;
  height: number;
  shape:
    | {
        type: "rectangle";
        form?: RectangleForm;
        paint: ShapePaint;
        stateColor?: StateColor;
        label?: ShapeLabel;
        binding?: TagBinding;
        boolColor?: BoolColor;
      }
    | {
        type: "ellipse";
        paint: ShapePaint;
        stateColor?: StateColor;
        label?: ShapeLabel;
        binding?: TagBinding;
        boolColor?: BoolColor;
      }
    | PolygonShape
    | {
        type: "text";
        textTranslations?: ProjectTranslations;
        text: string;
        style: TextStyle;
        binding?: TagBinding;
        slotBinding?: { slotName: string };
        equipmentProperty?: { field: EquipmentPropertyField };
        /** 配置ごとの文言（#345）。Symbol 定義の中の固定の文言だけに付けられる。 */
        textArgument?: TextArgumentReference;
        /** `"write"`: press to write the slot in place (requires `slotBinding`). */
        press?: "write";
        stateColors?: StateTextColors;
        format?: NumericFormat;
        boolDisplay?: TextBoolDisplay;
        /** 状態（整数・bit）で文言と色を替える（#598）。`binding` が要り、`boolDisplay` とは一緒に持てない。 */
        stateDisplay?: TextStateDisplay;
        /**
         * 指す警報の定義の状態で数値の文字色を変える（画面直下のタグを結合した Text だけ。
         * `binding` が要り、`boolDisplay` とは一緒に持てない）。
         * 仕様: docs/design/graphics/alarm-value-color.md
         */
        alarmColor?: { alarmId: string };
      }
    | {
        type: "symbol";
        symbolId: string;
        equipmentId?: string;
        colorMode: SymbolColorMode;
        /** 配置ごとの文言（#345）。宣言の id → 値。無い宣言は定義の文言を出す。 */
        textValues?: Record<string, SymbolTextValue>;
      }
    | { type: "image"; assetId: string; fit: ImageFit; crop?: ImageCrop }
    | { type: "screenView"; screenId: string; fit: "contain" }
    | { type: "trend"; trendId: string }
    | LevelShape
    | TableShape
    | ClockShape
    | SwitchShape
    | NavButtonShape
    | PageListShape
    | AlarmBadgeShape
    | AlarmBannerShape
    | EventListShape;
}
export interface PolylineObject extends BaseObject {
  shape: {
    type: "polyline";
    connections?: LineConnections;
    stateColor?: StateColor;
    binding?: TagBinding;
    boolColor?: BoolColor;
    points: Point[];
    strokeWidth: number;
    lineStyle?: LineStyle;
    arrow: LineArrow;
  };
}
export type LineArrow = "none" | "start" | "end" | "both";
/**
 * 塗りつぶした多角形。頂点は配置の枠に対する 0〜1 の割合で、外接矩形は枠そのもの
 * （x・y それぞれ最小 0・最大 1）。最後の点から最初の点へ閉じる。
 */
export interface PolygonShape {
  type: "polygon";
  points: Point[];
  paint: ShapePaint;
  stateColor?: StateColor;
  label?: ShapeLabel;
  binding?: TagBinding;
  boolColor?: BoolColor;
}
export type ScreenObject = LayoutObject | PolylineObject;
/** 図形（shape）の共用体。 */
export type Shape = ScreenObject["shape"];
/** 面の図形（塗りと枠線を持つ矩形・楕円・多角形。新しい面の図形はここに足す）。 */
export type AreaShape = Extract<
  Shape,
  { type: "rectangle" | "ellipse" | "polygon" }
>;
/** 面の図形かどうかの唯一の判定。 */
export function isAreaShape(shape: Shape): shape is AreaShape {
  return (
    shape.type === "rectangle" ||
    shape.type === "ellipse" ||
    shape.type === "polygon"
  );
}
/** 多角形の一直線の判定に使う許容差。Rust と同じ値。 */
const POLYGON_COLLINEAR_EPSILON = 1e-9;
/**
 * 多角形の頂点を検証する（schema の後に呼ぶ）。Rust の `validate_polygon_points` と
 * 同じ規則・同じ演算順。
 */
export function validatePolygonPoints(points: readonly Point[]): void {
  if (points.length < 3 || points.length > 64)
    throw new Error("多角形の頂点は3〜64個です");
  for (const p of points)
    if (
      !Number.isFinite(p.x) ||
      !Number.isFinite(p.y) ||
      p.x < 0 ||
      p.x > 1 ||
      p.y < 0 ||
      p.y > 1
    )
      throw new Error("多角形の頂点は0以上1以下の有限の値です");
  let minX = points[0].x,
    maxX = points[0].x,
    minY = points[0].y,
    maxY = points[0].y;
  for (const p of points) {
    minX = Math.min(minX, p.x);
    maxX = Math.max(maxX, p.x);
    minY = Math.min(minY, p.y);
    maxY = Math.max(maxY, p.y);
  }
  if (minX !== 0 || maxX !== 1 || minY !== 0 || maxY !== 1)
    throw new Error("多角形の頂点の外接矩形は枠（0〜1）に一致させてください");
  for (let i = 0; i < points.length; i++) {
    const a = points[i],
      b = points[(i + 1) % points.length];
    if (a.x === b.x && a.y === b.y)
      throw new Error("多角形の隣り合う頂点が同じです");
  }
  if (
    points.every((p) => Math.abs(p.x - p.y) < POLYGON_COLLINEAR_EPSILON) ||
    points.every((p) => Math.abs(p.x + p.y - 1) < POLYGON_COLLINEAR_EPSILON)
  )
    throw new Error("多角形の頂点がすべて一直線上にあります");
}
export interface LayerFolder {
  id: string;
  name: string;
  order: number;
  parentId?: string;
}
export const MAX_LAYER_FOLDERS = schema.$defs.layerFolders.maxItems;
export const MAX_FOLDER_DEPTH = 16;
export interface ImageAsset extends ImageMetadata {
  id: string;
}
export interface BackgroundImage {
  assetId: string;
  crop?: ImageCrop;
  fit: "contain" | "cover" | "stretch" | "original";
  opacity: number;
}
export interface GeometricGroup {
  id: string;
  name?: string;
  memberIds: string[];
}
/**
 * 交差のまたぎの形。`"arc"` は弧でまたぎ、下の線（またがれる線）はそのまま描く。
 * `"cut"` は弧を描かず、下の線（またがれる線）を交差点の前後で切る。仕様: docs/design/graphics/line-hop.md
 */
export type LineHopStyle = "arc" | "cut";
export type ProjectLocale = "ja" | "en";
export type ProjectTranslations = Partial<Record<ProjectLocale, string>>;
export interface Screen {
  conveyor?: import("./operator/conveyor").Conveyor;
  nameTranslations?: Partial<Record<ProjectLocale, string>>;
  groups: GeometricGroup[];
  backgroundImage?: BackgroundImage;
  folders: LayerFolder[];
  background: string;
  /** 画面直下の配管の交差のまたぎの形。無いときはまたがない。 */
  lineHops?: LineHopStyle;
  /**
   * 画面のひな形（#536）。この欄がある画面はページではなく、表の行ごとに展開して
   * 表示する（`expandProject`）。仕様: docs/design/editor/screen-template.md
   */
  template?: ScreenTemplate;
  id: string;
  name: string;
  width: number;
  height: number;
  objects: ScreenObject[];
}
export interface SymbolDefinition {
  readSlots?: SymbolReadSlot[];
  /** 「配置ごとの文言」の宣言（#345）。並びは Inspector の欄の並び。 */
  textArguments?: SymbolTextArgument[];
  folders: LayerFolder[];
  id: string;
  name: string;
  width: number;
  height: number;
  objects: ScreenObject[];
}
/** 運転表示の枠。中身がすべて空なら保存しない。仕様: docs/design/graphics/operator-frame.md */
export interface OperatorFrame {
  startScreenId?: string;
  headerScreenId?: string;
  footerScreenId?: string;
}
export interface Project {
  localization?: { defaultLocale: ProjectLocale; locales: ProjectLocale[] };
  operatorFrame?: OperatorFrame;
  /** 警報の定義。仕様: docs/design/runtime/alarm-stage3-design.md §3 */
  alarms?: AlarmSettings;
  recordingPlan?: DesiredRecordingPlan;
  trends?: TrendDefinition[];
  /** server の自動の処理。仕様: docs/design/runtime/server-automation.md §4.1 */
  automations?: Automation[];
  equipmentTypes?: EquipmentType[];
  equipment?: EquipmentInstance[];
  assets: ImageAsset[];
  manifest: {
    product: "banto-scada";
    schemaVersion: "0.37.0" | "0.38.0";
    projectId: string;
    projectRevision: number;
    minRuntimeVersion: "0.37.0" | "0.38.0";
    name: string;
  };
  screens: Screen[];
  symbols: SymbolDefinition[];
}
/** Prepare a copy for the current editor without mutating the source document. */
export function currentProject(project: Project): Project {
  if (project.manifest.schemaVersion === "0.38.0") return project;
  return {
    ...project,
    manifest: {
      ...project.manifest,
      schemaVersion: "0.38.0",
      minRuntimeVersion: "0.38.0",
    },
  };
}
const validate = generatedValidate as ValidateFunction<Project>;
/** schema がそのまま受け付ける保存版（0.1.0 は読込時に移す）。Rust の `SAVED_VERSIONS` と同じ。 */
const SAVED_VERSIONS = ["0.37.0", "0.38.0"] as const;

export function parseProject(json: string): Project {
  let value: unknown = JSON.parse(json);
  let migratedLegacy = false;
  if (
    (value as { manifest?: { schemaVersion?: unknown } } | null)?.manifest
      ?.schemaVersion === "0.1.0"
  ) {
    migratedLegacy = true;
    if (!legacy(value)) throw new Error("旧 Project の形式が不正です");
    const old = value as unknown as Project;
    value = {
      ...old,
      assets: [],
      manifest: {
        ...old.manifest,
        schemaVersion: "0.37.0",
        minRuntimeVersion: "0.37.0",
      },
      screens: old.screens.map((screen) => ({
        ...screen,
        groups: [],
        folders: [],
        objects: screen.objects.map((object) => ({
          ...object,
          rotation: 0,
          // 旧形式の移行。旧形式に無い図形を足しても対象を広げない。
          shape:
            object.shape.type === "rectangle" || object.shape.type === "ellipse"
              ? {
                  ...object.shape,
                  paint: {
                    fill: {
                      enabled: true,
                      paint: { type: "solid", color: object.fill!, alpha: 1 },
                    },
                    stroke: null,
                  },
                }
              : object.shape.type === "text"
                ? {
                    ...object.shape,
                    style: {
                      fontSize: Math.min(
                        512,
                        (object as LayoutObject).height * 0.7,
                      ),
                      fontWeight: "normal",
                      align: "left",
                    },
                  }
                : object.shape,
        })),
        background: "#0b1220",
      })),
      symbols: [],
    };
  }
  if (migratedLegacy) {
    for (const screen of (value as Project).screens)
      for (const object of screen.objects)
        if (isAreaShape(object.shape)) delete object.fill;
  }
  const version = (value as { manifest?: { schemaVersion?: unknown } } | null)
    ?.manifest?.schemaVersion;
  if (
    typeof version === "string" &&
    !(SAVED_VERSIONS as readonly string[]).includes(version)
  )
    throw new Error(
      `Project の版 ${version.slice(0, 40)} は開けません（開ける版: 0.1.0・${SAVED_VERSIONS.join("・")}）`,
    );
  normalizeProjectText(value);
  if (!validate(value))
    throw new Error(
      validate.errors
        ?.map((e) => `${e.instancePath || "/"} ${e.message}`)
        .join(" / "),
    );
  // 画面のひな形（#536）を展開する。以降の検査は、展開後の画面に、`template` の欄を
  // 外したひな形の画面を足した形（`check`）に当てる。返すのは保存した形。
  const saved = value;
  const expansion = expandScreenTemplates(saved);
  if (expansion && !validate(expansion.runtime)) {
    const error = validate.errors?.[0];
    throw new Error(
      locateTemplateError(
        expansion.origins,
        error?.instancePath ?? "",
        error?.message ?? "",
      ),
    );
  }
  const project = expansion?.check ?? saved;
  if (
    "recordingPlan" in project &&
    !validateRecordingPlan(project.recordingPlan)
  )
    throw new Error("記録希望設定の形式・重複・予算を確認してください");
  if (
    !validateTrendDefinitions({
      version: 1,
      kind: "trendDefinitions",
      definitions: project.trends ?? [],
    })
  )
    throw new Error("トレンド定義の形式・重複・予算を確認してください");
  const trendIds = new Set((project.trends ?? []).map((row) => row.id));
  for (const owner of [...project.screens, ...project.symbols]) {
    for (const object of owner.objects) {
      if (object.shape.type !== "trend") continue;
      if (!("background" in owner))
        throw new Error("Symbol定義にはトレンドを配置できません");
      if (!trendIds.has(object.shape.trendId))
        throw new Error("トレンドの参照先が見つかりません");
    }
  }
  const screenIds = new Set(project.screens.map((screen) => screen.id));
  for (const screen of project.screens)
    for (const object of screen.objects) {
      if (object.shape.type !== "navButton") continue;
      const { target } = object.shape;
      // ひな形の展開が置き換えるので、残っていれば普通の画面のボタン。
      if (target?.kind === "nextPage" || target?.kind === "previousPage")
        throw new Error(
          "「次のページ」「前のページ」の行き先は、ひな形の画面のボタンにだけ指定できます",
        );
      if (target?.kind === "screen" && !screenIds.has(target.screenId))
        throw new Error("画面切替ボタンの行き先の画面が見つかりません");
    }
  validateOperatorFrame(project.operatorFrame, project);
  validatePageLists(project);
  validateEventLists(project);
  validateAlarms(project.alarms);
  validateAlarmBadges(project);
  validateAlarmColors(project);
  validateAutomations(project);
  const ids = new Set([project.manifest.projectId]);
  const symbolIds = new Set(project.symbols.map((s) => s.id));
  const hashes = new Set<string>(),
    usedAssets = referencedAssets(project);
  let totalBytes = 0;
  for (const asset of project.assets) {
    if (ids.has(asset.id)) throw new Error("ID が重複しています");
    ids.add(asset.id);
    if (hashes.has(asset.sha256))
      throw new Error("同じ画像hashの資産宣言が重複しています");
    hashes.add(asset.sha256);
    if (asset.width * asset.height > 16_000_000)
      throw new Error("画像は1600万画素以下にしてください");
    totalBytes += asset.byteLength;
    if (!usedAssets.has(asset.id))
      throw new Error("未使用の画像資産宣言があります");
  }
  if (totalBytes > 64 * 1024 * 1024)
    throw new Error("Projectの画像容量が64MiBを超えています");
  if ([...usedAssets].some((id) => !project.assets.some((a) => a.id === id)))
    throw new Error("画像の資産が見つかりません");

  for (const owner of [...project.screens, ...project.symbols]) {
    if ("backgroundImage" in owner && owner.backgroundImage)
      imageCropViewBox(
        project.assets.find(
          (asset) => asset.id === owner.backgroundImage!.assetId,
        )!,
        owner.backgroundImage.crop,
      );
    if (ids.has(owner.id)) throw new Error("ID が重複しています");
    ids.add(owner.id);
    const folders = new Map(owner.folders.map((folder) => [folder.id, folder]));
    const folderOrders = new Set<number>();
    for (const folder of owner.folders) {
      if (ids.has(folder.id)) throw new Error("ID が重複しています");
      ids.add(folder.id);
      if (folderOrders.has(folder.order))
        throw new Error("フォルダーの order が重複しています");
      folderOrders.add(folder.order);
      const visited = new Set<string>();
      let current: LayerFolder | undefined = folder;
      while (current) {
        if (visited.has(current.id))
          throw new Error("フォルダーの親に循環があります");
        visited.add(current.id);
        if (visited.size > MAX_FOLDER_DEPTH)
          throw new Error("フォルダーの階層は16段までです");
        const parentId: string | undefined = current.parentId;
        if (parentId && !folders.has(parentId))
          throw new Error("同じ所有先の親フォルダーが見つかりません");
        current = parentId ? folders.get(parentId) : undefined;
      }
    }
    const orders = new Set<number>();
    for (const object of owner.objects) {
      if (object.folderId && !folders.has(object.folderId))
        throw new Error("同じ所有先の所属フォルダーが見つかりません");
      const shape = object.shape;
      if (shape.type === "image")
        imageCropViewBox(
          project.assets.find((a) => a.id === shape.assetId)!,
          shape.crop,
        );
      if (isAreaShape(shape) && shape.paint.fill.paint.type === "pattern") {
        const pattern = shape.paint.fill.paint;
        patternGeometry(pattern.kind, pattern.spacing, pattern.size);
      }

      if (
        isAreaShape(shape) &&
        "width" in object &&
        shape.paint.fill.paint.type === "radialGradient"
      ) {
        const { center, radius } = shape.paint.fill.paint;
        if (
          ![
            object.width * (center.x - radius),
            object.width * (center.x + radius),
            object.height * (center.y - radius),
            object.height * (center.y + radius),
          ].every(Number.isFinite)
        )
          throw new Error(
            "放射グラデーションの描画座標が有限の範囲を超えています。",
          );
      }
      if (
        isAreaShape(shape) &&
        "width" in object &&
        shape.paint.fill.paint.type === "linearGradient"
      ) {
        linearGradientEndpoints(
          object.width,
          object.height,
          shape.paint.fill.paint.angle,
        );
      }

      if (shape.type === "polygon") validatePolygonPoints(shape.points);
      if (shape.type === "level") validateLevelShape(shape);
      if (shape.type === "table")
        validateTableShape(shape, project.symbols.includes(owner));
      if (shape.type === "clock") validateClockShape(shape);
      // Rust の `Project::from_json` と同じ順で、タグの色を先に断る（#343）。
      if (project.symbols.includes(owner) && "boolColor" in shape)
        throw new Error("Symbol 定義内の図形にはタグの色を設定できません");
      // 図形の中の文字の状態表示は画面直下だけ（#598 D2=A）。schema の後なので binding と表示は揃う。
      if (
        project.symbols.includes(owner) &&
        isAreaShape(shape) &&
        shape.label?.binding
      )
        throw new Error(
          "Symbol 定義内の図形の文字にはタグの状態表示を設定できません",
        );
      if (
        project.symbols.includes(owner) &&
        "binding" in shape &&
        shape.binding
      )
        throw new Error("Symbol 定義内の直接タグ割り当てには対応していません");
      if (
        project.symbols.includes(owner) &&
        shape.type === "table" &&
        shape.cells.some((row) => row.some((cell) => cell.boolDisplay))
      )
        throw new Error("Symbol 定義内の表のセルにはbool表示を設定できません");
      if (
        project.symbols.includes(owner) &&
        shape.type === "table" &&
        shape.cells.some((row) => row.some((cell) => cell.binding))
      )
        throw new Error("Symbol 定義内の直接タグ割り当てには対応していません");
      if (ids.has(object.id)) throw new Error("ID が重複しています");
      ids.add(object.id);
      if (!Number.isSafeInteger(object.order))
        throw new Error("order is out of range");
      if (orders.has(object.order))
        throw new Error("同一定義内の order が重複しています");
      orders.add(object.order);
      if (shape.type === "symbol" && !symbolIds.has(shape.symbolId))
        throw new Error("Symbol 定義が見つかりません");
      if (
        shape.type === "polyline" &&
        shape.points.every(
          (p) => p.x === shape.points[0].x && p.y === shape.points[0].y,
        )
      )
        throw new Error("線には異なる2点が必要です");
    }
  }
  for (const screen of project.screens) validateGroups(screen, ids);
  validateEquipment(project, ids);
  validateSymbolSlots(project);
  validateSymbolTexts(project);
  validateStateColors(project);
  validateBoolColors(project);
  validateScreenTextDisplays(project);
  projectScreenReferences(project);
  validateConnections(project);
  return saved;
}
export function serializeProject(project: Project): string {
  const json = JSON.stringify(project, null, 2) + "\n";
  const canonical = parseProject(json);
  // Ordinary canonical content keeps the existing one-stringify path. Only input
  // separators (or harmless literal escaped matches) need the normalized output.
  return /\\r|\u2028|\u2029/u.test(json)
    ? JSON.stringify(canonical, null, 2) + "\n"
    : json;
}
export function getLayoutBounds(object: ScreenObject) {
  if ("width" in object)
    return { x: 0, y: 0, width: object.width, height: object.height };
  const xs = object.shape.points.map((p) => p.x),
    ys = object.shape.points.map((p) => p.y);
  const pad =
    object.shape.arrow !== "none"
      ? arrowSize(object.shape.strokeWidth)
      : object.shape.strokeWidth / 2;
  // 斜めの矢印は三角形の頂点が余白（arrowSize）より外へ出るので、頂点も含める。
  const heads = arrowHeadPoints(object.shape).flat(),
    minX = Math.min(Math.min(...xs) - pad, ...heads.map((p) => p.x)),
    minY = Math.min(Math.min(...ys) - pad, ...heads.map((p) => p.y)),
    maxX = Math.max(Math.max(...xs) + pad, ...heads.map((p) => p.x)),
    maxY = Math.max(Math.max(...ys) + pad, ...heads.map((p) => p.y));
  return { x: minX, y: minY, width: maxX - minX, height: maxY - minY };
}
/** Painted outline, used by selection, alignment, range and placement anchors. */
export function getLocalBounds(object: ScreenObject) {
  // 多角形は鋭い角の miter の先端が線幅の半分より外へ出るので、外形を別に計算する。
  if ("width" in object && object.shape.type === "polygon")
    return polygonStrokeBounds(
      polygonLocalPoints({ ...object, shape: object.shape }),
      object.shape.paint.stroke?.width ?? 0,
      object.shape.paint.stroke?.lineStyle,
    );
  const bounds = getLayoutBounds(object);
  const pad = isAreaShape(object.shape)
    ? (object.shape.paint.stroke?.width ?? 0) / 2
    : 0;
  return {
    x: bounds.x - pad,
    y: bounds.y - pad,
    width: bounds.width + 2 * pad,
    height: bounds.height + 2 * pad,
  };
}
export function getBounds(object: ScreenObject) {
  return rotatedBounds(
    getLocalBounds(object),
    rotationPivot(object),
    object.rotation,
    object,
  );
}
export function strokeOverflowIds(
  owner: Pick<Screen, "width" | "height" | "objects">,
): string[] {
  return owner.objects
    .filter((object) => {
      if (
        object.visible === false ||
        !isAreaShape(object.shape) ||
        !object.shape.paint.stroke
      )
        return false;
      const bounds = getBounds(object);
      return (
        object.x + bounds.x < 0 ||
        object.y + bounds.y < 0 ||
        object.x + bounds.x + bounds.width > owner.width ||
        object.y + bounds.y + bounds.height > owner.height
      );
    })
    .map((object) => object.id);
}
export function parsePoints(text: string): Point[] {
  return text
    .trim()
    .split(/\n/)
    .map((line) => {
      const parts = line
        .trim()
        .split(",")
        .map((p) => p.trim());
      if (
        parts.length !== 2 ||
        parts.some((p) => p === "") ||
        parts.some((p) => !Number.isFinite(Number(p)))
      )
        throw new Error("頂点は1行に x,y の形式で入力してください");
      return { x: Number(parts[0]), y: Number(parts[1]) };
    });
}

/** All current image references. History retains its own project declarations. */
export function referencedAssets(project: Project): Set<string> {
  return new Set(
    imageAssetReferences(project).map((reference) => reference.assetId),
  );
}

/** The fill paint is the sole color source for rectangle/ellipse. Other objects keep their own monochrome color. */
export function paintBaseColor(paint: FillPaint): PaintColor {
  return paint.type === "solid"
    ? paint
    : paint.type === "linearGradient" || paint.type === "radialGradient"
      ? paint.start
      : paint.foreground;
}
export function placementColor(object: ScreenObject): string {
  if (isAreaShape(object.shape)) {
    const paint = object.shape.paint.fill.paint;
    return paintBaseColor(paint).color;
  }
  return object.fill!;
}
