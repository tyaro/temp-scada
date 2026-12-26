import type { EndpointConnection, ConnectionEnd } from "../connections";
import type { BuiltinTemplate } from "../builtin-symbols";
import type { BindingReplacementRequest } from "../binding-replacement";
import type { PaintAlphaPatch } from "../selection-paint-alpha";
import type { EquipmentSlot, EquipmentBinding, SlotType } from "../equipment";
import type { BindingTableChange } from "../equipment-binding-table";
import type { TrendDefinition } from "../trend-definitions";
import type { AlarmDefinition } from "../alarms";
import type { AlarmLabelEdit } from "../alarm-labels";
import type { Automation } from "../automations";
import type { DesiredRecordingPlan } from "../recording-plan";
import type { ImageFit } from "../image-fit";
import type { PolygonVertexEdit } from "../polygon-frame";
import type { ImageCrop } from "../image-crop";
import type {
  EquipmentPropertyField,
  ProjectLocale,
  StateTextColors,
  TextBoolDisplay,
  TextStateDisplay,
  NumericFormat,
  StateColor,
  BoolColor,
  BackgroundImage,
  ImageAsset,
  LineStyle,
  LineArrow,
  LineHopStyle,
  Point,
  RectangleForm,
  ShapePaint,
  ShapeLabel,
  LevelShape,
  TableShape,
  ClockShape,
  SwitchShape,
  AlarmBadgeShape,
  AlarmBannerShape,
  EventListColumn,
  EventListSource,
  NavButtonShape,
  PageListShape,
  TagBinding,
  TextStyle,
} from "../project";
import type { SymbolSwapPlan, TextArgumentRemoval } from "../symbol-text";
export type AddKind =
  | "rectangle"
  | "ellipse"
  | "polygon"
  | "trapezoid"
  | "diamond"
  | "arrowTag"
  | "manualBox"
  | "terminal"
  | "processBox"
  | "logicAnd"
  | "logicOr"
  | "logicNot"
  | "logicSetReset"
  | "logicTimer"
  | "text"
  | "line"
  | "pipe"
  | "level"
  | "table"
  | "clock"
  | "switch"
  | "navButton"
  | "pageList"
  | "alarmBadge"
  | "alarmBanner"
  | "eventList"
  | "trend";
export interface ObjectPatch {
  translatedLabel?: string;
  translatedText?: string;
  opacity?: number;
  colorAlpha?: number;
  rotation?: number;
  /** Saved mirror attribute itself (local axis); false removes the key. */
  flipX?: boolean;
  flipY?: boolean;
  fontSize?: number;
  textStyle?: TextStyle;
  paint?: ShapePaint;
  /** 矩形の形（#344）。null は角のある矩形に戻す。 */
  rectangleForm?: RectangleForm | null;
  name?: string | null;
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  fill?: string;
  text?: string;
  binding?: TagBinding | null;
  slotBinding?: { slotName: string } | null;
  equipmentProperty?: { field: EquipmentPropertyField } | null;
  /** 押すとその場で書く（#312 W1a。slot を表示元にした Text だけ）。null は削除。 */
  press?: "write" | null;
  stateColors?: StateTextColors | null;
  format?: NumericFormat | null;
  /** Screen-level bool display of a tag-bound Text; null removes it. */
  boolDisplay?: TextBoolDisplay | null;
  /** 画面直下のタグを結合した Text の状態の表（#598）。null は削除。 */
  stateDisplay?: TextStateDisplay | null;
  /**
   * 画面直下のタグを結合した Text の警報の色（指す警報の定義）。null は削除。
   * 仕様: docs/design/graphics/alarm-value-color.md
   */
  alarmColor?: { alarmId: string } | null;
  /** Limits, direction and background of a level; no background clears it. */
  level?: Pick<LevelShape, "direction" | "min" | "max" | "background">;
  /** Whole content of a table; a missing border or background clears it. */
  table?: Omit<TableShape, "type">;
  /** Format, seconds and text style of a clock. */
  clock?: Omit<ClockShape, "type">;
  /** Slot, direction and text style of a switch (#312 W2a). */
  switchShape?: Omit<SwitchShape, "type">;
  /** Target, text and text style of an alarm badge; a missing limit clears it. */
  alarmBadge?: Omit<AlarmBadgeShape, "type">;
  /** Text style of an alarm banner. */
  alarmBanner?: Omit<AlarmBannerShape, "type">;
  /** 警報の一覧の見出し（空は既定）・その訳・文字サイズ。 */
  eventList?: { title: string; translatedTitle: string; fontSize: number };
  /** 警報の一覧に出すもの。列と ACK は、出すものの既定に戻る。 */
  eventListSource?: EventListSource;
  /** 警報の一覧の列（並び順）。見た目とは別に、押すたびに確定する。 */
  eventListColumns?: EventListColumn[];
  /** 警報の一覧から ACK できるか。 */
  eventListAck?: boolean;
  /** 出す警報の表の id。null はすべての警報。 */
  eventListTable?: string | null;
  /** Whole content of a nav button; a missing target or current color clears it. */
  navButton?: Omit<NavButtonShape, "type">;
  /** Layout and colors of a page list; a missing current color clears it. */
  pageList?: Omit<PageListShape, "type" | "screenIds">;
  /** 画面の一覧に並べる画面（並び順）。見た目とは別に、押すたびに確定する。 */
  pageListScreens?: string[];
  stateColor?: StateColor | null;
  /**
   * 画面直下の矩形・楕円・多角形・線のタグの色（#343 B3）。タグと色は両方あるか両方ないかなので、
   * 1 つの項目でまとめて付け外しする。null は両方を消す。
   */
  tagColor?: { binding: TagBinding; boolColor: BoolColor } | null;
  /** 面の図形の中の文字（#305）。null は削除。文言は改行を正規化して保存契約と同じ検査をする。 */
  label?: ShapeLabel | null;
  symbolId?: string;
  /**
   * `symbolId` で別の定義へ替えるときの、確かめた値の行き先（#345）。消える値があれば要る。
   * 今の Project から作り直した計画と違えば、何も変えずに断る。
   */
  symbolSwap?: SymbolSwapPlan;
  /** 配置ごとの文言（#345）。宣言の id → 値。null は既定に戻す。無い宣言はそのまま。 */
  textValues?: Record<string, TextValuePatch | null>;
  /**
   * 定義の中の文字に付ける「配置ごとの文言」の宣言（#345）。null は外す。
   * `create` があれば、その名前の宣言を同じ操作で作る（id は呼び出し側で決める）。
   */
  textArgument?: { argumentId: string; create?: string } | null;
  equipmentId?: string | null;
  sourceScreenId?: string;
  trendId?: string;
  colorMode?: "monochrome" | "definition";
  points?: Point[];
  /**
   * 多角形の頂点の編集（Inspector の頂点の欄）。点は今の枠の左上を原点とする実寸、
   * `{ keep: i }` は今の頂点を触らずに残す。枠の作り直し（`reframePolygon`）を通す。
   */
  polygonVertices?: PolygonVertexEdit[];
  strokeWidth?: number;
  arrow?: LineArrow;
  lineStyle?: LineStyle;
}
/** 配置ごとの文言 1 つの変更。訳を省略すると、今の訳を残す（空の文言では消す）。 */
export interface TextValuePatch {
  text: string;
  translatedText?: string;
}
export interface OutlineStylePatch {
  lineStyle?: LineStyle;
  mode?: "none" | "enabled";
  color?: string;
  width?: number;
}
export type AlignMode =
  "left" | "right" | "top" | "bottom" | "center-x" | "center-y";
export type ScreenCommand =
  | {
      type: "set-background-image";
      screenId: string;
      image: BackgroundImage | null;
      asset?: ImageAsset;
    }
  | {
      type: "create-screen";
      name: string;
      width: number;
      height: number;
      background?: string;
    }
  | {
      type: "update-screen";
      translatedName?: string;
      background?: string;
      /** 交差のまたぎの形。false はまたがない（`lineHops` を消す）。省略は変えない。 */
      lineHops?: LineHopStyle | false;
      screenId: string;
      name: string;
      width: number;
      height: number;
    }
  | { type: "reorder-screen"; screenId: string; direction: "up" | "down" }
  | { type: "duplicate-screen"; screenId: string }
  | { type: "remove-screen"; screenId: string }
  | ScreenTemplateCommand;
/** 画面のひな形と表の行（#536）。`screenId` はひな形の画面。 */
export type ScreenTemplateCommand = { screenId: string } & (
  | { type: "make-screen-template" }
  | { type: "clear-screen-template" }
  | { type: "add-template-parameter"; name: string }
  | { type: "rename-template-parameter"; name: string; newName: string }
  | { type: "remove-template-parameter"; name: string }
  /** `equipment` は、ひな形に置いた機器の id → 新しい行の機器の id。 */
  | { type: "add-template-row"; equipment?: Record<string, string> }
  | {
      type: "duplicate-template-row";
      rowId: string;
      equipment?: Record<string, string>;
    }
  | {
      /** CSV の取り込み（#536 T3）。行は消さない。 */
      type: "import-template-rows";
      rows: {
        /** 変える行。`null` は新しい行として末尾に足す。 */
        rowId: string | null;
        /** 書いた引数だけを変える。 */
        values: Record<string, string>;
        /** 空の文字は訳を消す。 */
        translations?: {
          locale: ProjectLocale;
          values: Record<string, string>;
        };
        /** ひな形に置いた機器の id → 行の機器の id（空は対応を消す）。 */
        equipment?: Record<string, string>;
      }[];
    }
  | {
      type: "set-template-equipment";
      /** ひな形に置く（置いた）機器。 */
      equipmentId: string;
      /** 行の id → その行の機器、全ページで共通、または指定を外す（`null`）。 */
      targets: Record<string, string> | "shared" | null;
    }
  | {
      /** 行のページで部品を隠す・出す（T4）。 */
      type: "set-template-hidden";
      rowId: string;
      objectIds: string[];
      hidden: boolean;
    }
  | { type: "remove-template-row"; rowId: string }
  | { type: "move-template-row"; rowId: string; direction: "up" | "down" }
  | {
      type: "set-template-values";
      /** 行の id → 引数の名前 → 値。 */
      values: Record<string, Record<string, string>>;
      /** 値の訳。空の文字は訳を消す。 */
      translations?: {
        locale: ProjectLocale;
        values: Record<string, Record<string, string>>;
      };
      /** 行の id → ひな形に置いた機器の id → その行の機器の id（空は対応を消す）。 */
      equipment?: Record<string, Record<string, string>>;
    }
);
export type ObjectCommand = (
  | {
      type: "set-line-connection";
      screenId: string;
      objectId: string;
      endpoint: ConnectionEnd;
      connection: EndpointConnection | null;
    }
  | { type: "group"; screenId: string; objectIds: string[]; name?: string }
  | { type: "ungroup"; screenId: string; groupId: string }
  | { type: "rename-group"; screenId: string; groupId: string; name?: string }
  | {
      type: "rotate-groups";
      screenId: string;
      objectIds: string[];
      delta: 90 | -90;
    }
  | {
      type: "set-group-state";
      screenId: string;
      groupId: string;
      locked?: boolean;
      visible?: boolean;
    }
  | {
      type: "reorder-group";
      screenId: string;
      groupId: string;
      direction: "front" | "back" | "forward" | "backward";
    }
  | {
      type: "add-screen-view";
      screenId: string;
      sourceScreenId: string;
      frame: { x: number; y: number; width: number; height: number };
    }
  | {
      type: "add-image";
      screenId: string;
      asset: ImageAsset;
      frame: { x: number; y: number; width: number; height: number };
    }
  | {
      type: "replace-image";
      screenId: string;
      objectId: string;
      asset: ImageAsset;
    }
  | {
      type: "set-image-crop";
      screenId: string;
      objectId: string;
      crop: ImageCrop | null;
    }
  | { type: "set-image-fit"; screenId: string; objectId: string; fit: ImageFit }
  | { type: "reset-image-ratio"; screenId: string; objectId: string }
  | {
      type: "create-folder";
      screenId: string;
      name: string;
      parentId: string | null;
    }
  | { type: "rename-folder"; screenId: string; folderId: string; name: string }
  | {
      type: "reorder-folder";
      screenId: string;
      folderId: string;
      direction: "up" | "down";
    }
  | {
      type: "move-folder";
      screenId: string;
      folderId: string;
      parentId: string | null;
    }
  | {
      type: "reorder-folder-relative";
      screenId: string;
      folderId: string;
      targetFolderId: string;
      position: "before" | "after";
    }
  | {
      type: "reorder-relative";
      screenId: string;
      objectIds: string[];
      targetObjectId: string;
      position: "before" | "after";
    }
  | { type: "remove-folder"; screenId: string; folderId: string }
  | {
      type: "set-folder";
      screenId: string;
      objectIds: string[];
      folderId: string | null;
    }
  | {
      type: "distribute";
      screenId: string;
      objectIds: string[];
      axis: "x" | "y";
    }
  | {
      type: "duplicate-array";
      screenId: string;
      objectIds: string[];
      columns: number;
      rows: number;
      stepX: number;
      stepY: number;
    }
  | {
      type: "distribute-gaps";
      screenId: string;
      objectIds: string[];
      axis: "x" | "y";
    }
  | {
      type: "set-outline-style";
      screenId: string;
      objectIds: string[];
      patch: OutlineStylePatch;
    }
  | {
      type: "set-line-style";
      screenId: string;
      objectIds: string[];
      patch: {
        strokeWidth?: number;
        arrow?: LineArrow;
        lineStyle?: LineStyle;
      };
    }
  | {
      type: "set-text-style";
      screenId: string;
      objectIds: string[];
      patch: Partial<TextStyle>;
    }
  | {
      type: "set-size";
      screenId: string;
      objectIds: string[];
      width?: number;
      height?: number;
    }
  | {
      type: "set-paint-alpha";
      screenId: string;
      objectIds: string[];
      patch: PaintAlphaPatch;
    }
  | {
      type: "set-opacity";
      screenId: string;
      objectIds: string[];
      opacity: number;
    }
  | {
      type: "set-color";
      screenId: string;
      objectIds: string[];
      fill: string;
      convertDefinitionSymbols?: boolean;
    }
  | {
      type: "set-visibility";
      screenId: string;
      objectId: string;
      visible: boolean;
    }
  | { type: "set-lock"; screenId: string; objectId: string; locked: boolean }
  | {
      type: "paste";
      screenId: string;
      text: string;
      origin: string;
      center: Point;
      offset?: number;
    }
  | {
      type: "move-vertex";
      screenId: string;
      objectId: string;
      index: number;
      /**
       * 折れ線は配置の中の頂点。多角形は今の枠の左上を原点とする実寸の頂点で、
       * 枠の作り直し（`reframePolygon`）を通す。
       */
      point: Point;
    }
  | {
      /** Mirror on screen around each placement's own pivot; one history entry. */
      type: "flip";
      screenId: string;
      objectIds: string[];
      axis: "x" | "y";
    }
  | {
      type: "move-many";
      screenId: string;
      objectIds: string[];
      dx: number;
      dy: number;
    }
  | {
      type: "duplicate-many";
      screenId: string;
      objectIds: string[];
    }
  | {
      type: "align";
      screenId: string;
      objectIds: string[];
      alignment: AlignMode;
    }
  | { type: "remove-many"; screenId: string; objectIds: string[] }
  | { type: "add"; screenId: string; kind: AddKind; center?: Point }
  | {
      /**
       * 作図した線を置く（#306 E4）。`points` は world の頂点（始点が配置の位置）。
       * 接続は画面直下だけで、確定の追従と検査を通る。Undo 1 回で線ごと消える。
       */
      type: "add-polyline";
      screenId: string;
      kind: "line" | "pipe";
      points: Point[];
      connections?: { start?: EndpointConnection; end?: EndpointConnection };
    }
  | {
      type: "add-symbol";
      screenId: string;
      template: BuiltinTemplate;
      center?: Point;
    }
  | { type: "update"; screenId: string; objectId: string; patch: ObjectPatch }
  | { type: "make-symbol-unique"; screenId: string; objectId: string }
  | { type: "make-trend-unique"; screenId: string; objectId: string }
  | { type: "duplicate"; screenId: string; objectId: string }
  | {
      type: "reorder";
      screenId: string;
      objectId: string;
      direction: "front" | "back" | "forward" | "backward";
    }
  | { type: "remove"; screenId: string; objectId: string }
) & { definitionId?: string };

export type EquipmentCommand =
  | {
      type: "create-equipment-type";
      name: string;
      translatedName?: string;
      slots: EquipmentSlot[];
    }
  | {
      type: "update-equipment-type";
      translatedName?: string;
      typeId: string;
      name: string;
      slots: EquipmentSlot[];
    }
  | { type: "remove-equipment-type"; typeId: string }
  | {
      type: "create-equipment";
      typeId: string;
      code: string;
      name: string;
      translatedName?: string;
      bindings: EquipmentBinding[];
    }
  | {
      type: "update-equipment";
      equipmentId: string;
      code: string;
      name: string;
      translatedName?: string;
      bindings: EquipmentBinding[];
    }
  | { type: "remove-equipment"; equipmentId: string }
  | { type: "assign-equipment-tags"; changes: BindingTableChange[] };
export type ProjectCommand =
  | {
      type: "save-recording-plan";
      plan: DesiredRecordingPlan;
      expected: DesiredRecordingPlan | null;
    }
  | { type: "remove-recording-plan"; expected: DesiredRecordingPlan }
  | {
      type: "save-trend";
      definition: TrendDefinition;
      create: boolean;
      placement?: {
        screenId: string;
        frame: { x: number; y: number; width: number; height: number };
      };
    }
  | { type: "remove-trend"; trendId: string }
  | { type: "update-project"; name: string }
  | {
      type: "set-operator-frame";
      /** 空の欄は外す。すべて空なら `operatorFrame` を消す。 */
      frame: {
        startScreenId?: string;
        headerScreenId?: string;
        footerScreenId?: string;
      };
    }
  /** 警報の定義。追加は呼び出し側で id を決める（追加した行を選ぶため）。 */
  | { type: "add-alarm-definition"; definition: AlarmDefinition }
  | { type: "update-alarm-definition"; definition: AlarmDefinition }
  | { type: "duplicate-alarm-definition"; definitionId: string; id: string }
  | { type: "remove-alarm-definition"; definitionId: string }
  /** CSV の取込（#480）。id が空の定義は新しい id で末尾に足し、ほかは同じ id を置き換える。 */
  | { type: "import-alarm-definitions"; definitions: AlarmDefinition[] }
  | { type: "set-alarm-blink"; blinkUnacked: boolean }
  /** 警報の種別・表・区分の項目（#480 L3）。 */
  | { type: "edit-alarm-labels"; edit: AlarmLabelEdit }
  /** server の自動の処理（S10b A3-3）。追加・複製は呼び出し側で id を決める。 */
  | { type: "add-automation"; automation: Automation }
  | { type: "update-automation"; automation: Automation }
  | { type: "duplicate-automation"; automationId: string; id: string }
  | { type: "remove-automation"; automationId: string }
  | ({ type: "replace-binding-reference" } & BindingReplacementRequest)
  | EquipmentCommand;
export type SymbolCommand =
  | {
      type: "add-symbol-slot";
      symbolId: string;
      name: string;
      slotType: SlotType;
    }
  | {
      type: "update-symbol-slot";
      symbolId: string;
      slotName: string;
      name: string;
      slotType: SlotType;
    }
  | { type: "remove-symbol-slot"; symbolId: string; slotName: string }
  /** 「配置ごとの文言」の宣言（#345）。追加は呼び出し側で id を決める。 */
  | {
      type: "add-text-argument";
      symbolId: string;
      argumentId: string;
      name: string;
    }
  | {
      type: "rename-text-argument";
      symbolId: string;
      argumentId: string;
      name: string;
    }
  | {
      type: "move-text-argument";
      symbolId: string;
      argumentId: string;
      direction: "up" | "down";
    }
  | {
      type: "remove-text-argument";
      symbolId: string;
      argumentId: string;
      /** 確かめた、消えるもの。今の Project から作り直したものと違えば断る。 */
      confirmed: TextArgumentRemoval;
    }
  | {
      type: "add-symbol-readout";
      symbolId: string;
      requireExisting?: boolean;
      slotName: string;
      slotType: SlotType;
    }
  | { type: "create-symbol"; name: string; width: number; height: number }
  | {
      type: "update-symbol";
      symbolId: string;
      name: string;
      width: number;
      height: number;
    }
  | { type: "duplicate-symbol"; symbolId: string }
  | { type: "remove-symbol"; symbolId: string }
  | {
      type: "place-symbol";
      symbolId: string;
      screenId: string;
      center?: Point;
    };

export type EditCommand =
  ProjectCommand | ScreenCommand | ObjectCommand | SymbolCommand;

type CommandScopeMap = {
  [K in EditCommand["type"]]: K extends ObjectCommand["type"]
    ? "object"
    : K extends ScreenCommand["type"]
      ? "screen"
      : K extends ProjectCommand["type"]
        ? "project"
        : K extends SymbolCommand["type"]
          ? "symbol"
          : never;
};

const commandScopes = {
  "set-background-image": "screen",
  "create-screen": "screen",
  "update-screen": "screen",
  "reorder-screen": "screen",
  "duplicate-screen": "screen",
  "remove-screen": "screen",
  "make-screen-template": "screen",
  "clear-screen-template": "screen",
  "add-template-parameter": "screen",
  "rename-template-parameter": "screen",
  "remove-template-parameter": "screen",
  "add-template-row": "screen",
  "duplicate-template-row": "screen",
  "remove-template-row": "screen",
  "move-template-row": "screen",
  "set-template-equipment": "screen",
  "set-template-hidden": "screen",
  "import-template-rows": "screen",
  "set-template-values": "screen",
  "add-screen-view": "object",
  "add-image": "object",
  "replace-image": "object",
  "set-image-crop": "object",
  "set-image-fit": "object",
  "reset-image-ratio": "object",
  "create-folder": "object",
  "rename-folder": "object",
  "reorder-folder": "object",
  "reorder-folder-relative": "object",
  "reorder-relative": "object",
  "move-folder": "object",
  "remove-folder": "object",
  "set-folder": "object",
  distribute: "object",
  "distribute-gaps": "object",
  "set-outline-style": "object",
  "set-line-style": "object",
  "set-color": "object",
  "set-opacity": "object",
  "set-paint-alpha": "object",
  "set-size": "object",
  "set-text-style": "object",
  "set-visibility": "object",
  "set-lock": "object",
  group: "object",
  ungroup: "object",
  "rename-group": "object",
  "rotate-groups": "object",
  "set-group-state": "object",
  "reorder-group": "object",
  paste: "object",
  "move-vertex": "object",
  "set-line-connection": "object",
  "move-many": "object",
  flip: "object",
  "duplicate-many": "object",
  "duplicate-array": "object",
  align: "object",
  "remove-many": "object",
  add: "object",
  "add-polyline": "object",
  "add-symbol": "object",
  update: "object",
  "make-symbol-unique": "object",
  "make-trend-unique": "object",
  "save-trend": "project",
  "save-recording-plan": "project",
  "remove-recording-plan": "project",
  "remove-trend": "project",
  duplicate: "object",
  reorder: "object",
  remove: "object",
  "update-project": "project",
  "set-operator-frame": "project",
  "add-alarm-definition": "project",
  "update-alarm-definition": "project",
  "duplicate-alarm-definition": "project",
  "remove-alarm-definition": "project",
  "import-alarm-definitions": "project",
  "set-alarm-blink": "project",
  "edit-alarm-labels": "project",
  "add-automation": "project",
  "update-automation": "project",
  "duplicate-automation": "project",
  "remove-automation": "project",
  "replace-binding-reference": "project",
  "create-equipment-type": "project",
  "update-equipment-type": "project",
  "remove-equipment-type": "project",
  "create-equipment": "project",
  "update-equipment": "project",
  "remove-equipment": "project",
  "assign-equipment-tags": "project",

  "create-symbol": "symbol",
  "update-symbol": "symbol",
  "add-symbol-readout": "symbol",
  "add-symbol-slot": "symbol",
  "update-symbol-slot": "symbol",
  "remove-symbol-slot": "symbol",
  "add-text-argument": "symbol",
  "rename-text-argument": "symbol",
  "move-text-argument": "symbol",
  "remove-text-argument": "symbol",
  "duplicate-symbol": "symbol",
  "remove-symbol": "symbol",
  "place-symbol": "symbol",
} satisfies CommandScopeMap;

export function isObjectCommand(
  command: EditCommand,
): command is ObjectCommand {
  return commandScopes[command.type] === "object";
}

export function isSymbolCommand(
  command: EditCommand,
): command is SymbolCommand {
  return commandScopes[command.type] === "symbol";
}

export function isScreenCommand(
  command: EditCommand,
): command is ScreenCommand {
  return commandScopes[command.type] === "screen";
}

const templateCommands: Record<ScreenTemplateCommand["type"], true> = {
  "make-screen-template": true,
  "clear-screen-template": true,
  "add-template-parameter": true,
  "rename-template-parameter": true,
  "remove-template-parameter": true,
  "add-template-row": true,
  "duplicate-template-row": true,
  "remove-template-row": true,
  "move-template-row": true,
  "set-template-equipment": true,
  "set-template-hidden": true,
  "import-template-rows": true,
  "set-template-values": true,
};

export function isScreenTemplateCommand(
  command: EditCommand,
): command is ScreenTemplateCommand {
  return Object.hasOwn(templateCommands, command.type);
}

export type FolderStructureCommand = Extract<
  ObjectCommand,
  {
    type:
      | "create-folder"
      | "rename-folder"
      | "reorder-folder"
      | "reorder-folder-relative"
      | "move-folder"
      | "remove-folder";
  }
>;
export type FolderAssignmentCommand = Extract<
  ObjectCommand,
  { type: "set-folder" }
>;

export type ImagePlacementCommand = Extract<
  ObjectCommand,
  { type: "add-image" }
>;
export type ImageEditCommand = Extract<
  ObjectCommand,
  {
    type:
      | "replace-image"
      | "set-image-crop"
      | "set-image-fit"
      | "reset-image-ratio";
  }
>;

export function isProjectCommand(
  command: EditCommand,
): command is ProjectCommand {
  return commandScopes[command.type] === "project";
}
export type ObjectStateCommand = Extract<
  ObjectCommand,
  { type: "set-visibility" | "set-lock" }
>;
export type ScreenViewPlacementCommand = Extract<
  ObjectCommand,
  { type: "add-screen-view" }
>;
export type PasteCommand = Extract<ObjectCommand, { type: "paste" }>;
export type GroupCommand = Extract<
  ObjectCommand,
  {
    type:
      | "group"
      | "ungroup"
      | "rename-group"
      | "rotate-groups"
      | "set-group-state"
      | "reorder-group";
  }
>;
export function isGroupCommand(
  command: ObjectCommand,
): command is GroupCommand {
  return [
    "group",
    "ungroup",
    "rename-group",
    "rotate-groups",
    "set-group-state",
    "reorder-group",
  ].includes(command.type);
}
export type SelectionCommand = Exclude<
  Extract<ObjectCommand, { objectIds: string[] }>,
  GroupCommand
>;
export type ObjectCreationCommand = Extract<
  ObjectCommand,
  { type: "add" | "add-symbol" }
>;
export type SingleObjectCommand = Exclude<
  Extract<ObjectCommand, { objectId: string }>,
  ObjectStateCommand
>;
