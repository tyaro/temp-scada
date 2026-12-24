import type { Point, RectangleForm, TextStyle } from "./project";

const round = (v: number) => Math.round(v * 10000) / 10000;

/** AND の外周。左が直線、右が半円（円弧 16 分割）。19 点。 */
function andPoints(): Point[] {
  const arc = Array.from({ length: 16 }, (_, k) => {
    const t = ((k + 1) * Math.PI) / 16;
    return {
      x: round(0.5 + 0.5 * Math.sin(t)),
      y: round(0.5 - 0.5 * Math.cos(t)),
    };
  });
  return [{ x: 0, y: 0 }, { x: 0.5, y: 0 }, ...arc, { x: 0, y: 1 }];
}

/**
 * OR の外周。上下の 2 本の円弧が右の尖りで合い（各 12 分割）、左は内へ凹む円弧（12 分割）。
 * 36 点。円弧は 2 次ベジエを折れ線にしたもの。
 */
function orPoints(): Point[] {
  const top = (t: number): Point => ({
    x: round(1.1 * t * (1 - t) + t * t),
    y: round(0.5 * t * t),
  });
  const left = (t: number): Point => ({
    x: round(t * (1 - t)),
    y: round(1 - t),
  });
  const steps = Array.from({ length: 12 }, (_, k) => (k + 1) / 12);
  return [
    { x: 0, y: 0 },
    ...steps.map(top),
    ...steps
      .slice(0, 11)
      .reverse()
      .map((t) => {
        const q = top(t);
        return { x: q.x, y: round(1 - q.y) };
      }),
    { x: 0, y: 1 },
    ...steps.slice(0, 11).map(left),
  ];
}

/**
 * 多角形を挿入するときの初期形。頂点は枠に対する割合で、外接矩形は 0〜1 にぴったり合う。
 * 枠の大きさは矩形の挿入と同じ（160 × 100）。設計は `docs/design/graphics/polygon.md` の「編集」。
 */
export const POLYGON_PRESETS = {
  polygon: {
    label: "多角形",
    points: [
      { x: 0.5, y: 0 },
      { x: 1, y: 1 },
      { x: 0, y: 1 },
    ],
  },
  /** ホッパー・シュートの胴。上が広い。 */
  trapezoid: {
    label: "台形",
    points: [
      { x: 0, y: 0 },
      { x: 1, y: 0 },
      { x: 0.75, y: 1 },
      { x: 0.25, y: 1 },
    ],
  },
  /** フロー図の分岐。 */
  diamond: {
    label: "ひし形",
    points: [
      { x: 0.5, y: 0 },
      { x: 1, y: 0.5 },
      { x: 0.5, y: 1 },
      { x: 0, y: 0.5 },
    ],
  },
  /** 行き先の札。右側が矢じり形の五角形。 */
  arrowTag: {
    label: "行き先の札",
    points: [
      { x: 0, y: 0 },
      { x: 0.8, y: 0 },
      { x: 1, y: 0.5 },
      { x: 0.8, y: 1 },
      { x: 0, y: 1 },
    ],
  },
  /** フロー図の手入力の箱。上辺が右上がりの四角形。 */
  manualBox: {
    label: "手入力の箱",
    points: [
      { x: 0, y: 0.25 },
      { x: 1, y: 0 },
      { x: 1, y: 1 },
      { x: 0, y: 1 },
    ],
  },
  /** 論理図の AND（#313 P2）。文字なし。 */
  logicAnd: {
    label: "AND",
    points: andPoints(),
    size: { width: 100, height: 100 },
  },
  /** 論理図の OR。文字なし。 */
  logicOr: {
    label: "OR",
    points: orPoints(),
    size: { width: 100, height: 100 },
  },
  /** 論理図の NOT。三角だけでは反転と読めないので初期の文字を `NOT` にする。 */
  logicNot: {
    label: "NOT",
    points: [
      { x: 0, y: 0 },
      { x: 1, y: 0.5 },
      { x: 0, y: 1 },
    ],
    size: { width: 100, height: 100 },
    initialLabel: { text: "NOT", align: "center" },
  },
} as const satisfies Record<
  string,
  {
    label: string;
    points: Point[];
    size?: { width: number; height: number };
    initialLabel?: InitialLabel;
  }
>;

/**
 * 初期形が持つ最初の `label`（文言と寄せ、必要なら文字の大きさ）。色は挿入のときに決める。
 * `fontSize` が無ければ図形の文字の既定（16）。
 */
export interface InitialLabel {
  text: string;
  align: NonNullable<TextStyle["align"]>;
  fontSize?: number;
}

/**
 * 文字つき矩形の初期形（論理図の SET／RESET・タイマ、#313 P2）。図形は矩形のまま、
 * 初期の `label` と大きさだけを持つ。保存形式は矩形と同じ。
 */
export const LABELED_RECTANGLE_PRESETS = {
  logicSetReset: {
    label: "SET／RESET",
    size: { width: 80, height: 100 },
    // 行の間隔は文字の大きさの 1.2 倍。14 で 4 行（S・空行 2・R）にすると、高さ 100 の枠で
    // S と R の中心が 24.8・75.2 になり、左辺の入力の接続点 0.25・0.75 に揃う（#313）。
    // 左揃えは枠線から 2px しか離れないので中央に寄せる。
    initialLabel: { text: "S\n\n\nR", align: "center", fontSize: 14 },
  },
  logicTimer: {
    label: "タイマ",
    size: { width: 80, height: 60 },
    initialLabel: { text: "T", align: "center" },
  },
} as const satisfies Record<
  string,
  {
    label: string;
    size: { width: number; height: number };
    initialLabel: InitialLabel;
  }
>;

export type LabeledRectanglePresetKind = keyof typeof LABELED_RECTANGLE_PRESETS;

export function isLabeledRectanglePreset(
  kind: string,
): kind is LabeledRectanglePresetKind {
  return Object.hasOwn(LABELED_RECTANGLE_PRESETS, kind);
}

/**
 * 形つきの矩形の初期形（#344）。フロー図の端子と、定義済みの処理を表す箱。縦線は枠線と
 * 同じ線で描くので、`processBox` は枠線も持って入る。
 */
export const RECTANGLE_FORM_PRESETS: Record<
  "terminal" | "processBox",
  {
    label: string;
    size: { width: number; height: number };
    form: RectangleForm;
    stroke: { color: string; width: number } | null;
  }
> = {
  terminal: {
    label: "端子",
    size: { width: 140, height: 56 },
    form: { type: "rounded", ratio: 0.5 },
    stroke: null,
  },
  processBox: {
    label: "両脇に縦線の箱",
    size: { width: 160, height: 56 },
    form: { type: "sideLines", inset: 12 },
    stroke: { color: "#1e293b", width: 2 },
  },
};
export function isRectangleFormPreset(
  kind: string,
): kind is keyof typeof RECTANGLE_FORM_PRESETS {
  return Object.hasOwn(RECTANGLE_FORM_PRESETS, kind);
}

/** 部品パレットの分類「論理・フロー」に置く部品か。 */
export function isLogicFlowKind(kind: string): boolean {
  return isLogicSymbolKind(kind) || isRectangleFormPreset(kind);
}

/** 論理図の記号。 */
export const LOGIC_SYMBOL_KINDS = [
  "logicAnd",
  "logicOr",
  "logicNot",
  "logicSetReset",
  "logicTimer",
] as const;
export type LogicSymbolKind = (typeof LOGIC_SYMBOL_KINDS)[number];
export function isLogicSymbolKind(kind: string): kind is LogicSymbolKind {
  return (LOGIC_SYMBOL_KINDS as readonly string[]).includes(kind);
}

interface PresetMeta {
  label: string;
  size?: { width: number; height: number };
  initialLabel?: InitialLabel;
}

function presetMeta(kind: string): PresetMeta | undefined {
  return isPolygonPreset(kind)
    ? POLYGON_PRESETS[kind]
    : isLabeledRectanglePreset(kind)
      ? LABELED_RECTANGLE_PRESETS[kind]
      : isRectangleFormPreset(kind)
        ? RECTANGLE_FORM_PRESETS[kind]
        : undefined;
}

/** 初期形の挿入時の大きさ。無ければ矩形の挿入と同じ 160 × 100。 */
export function presetSize(kind: string): { width: number; height: number } {
  return presetMeta(kind)?.size ?? { width: 160, height: 100 };
}

/** 初期形が最初から持つ `label`（なければ undefined）。 */
export function presetInitialLabel(kind: string): InitialLabel | undefined {
  return presetMeta(kind)?.initialLabel;
}

export type PolygonPresetKind = keyof typeof POLYGON_PRESETS;

export function isPolygonPreset(kind: string): kind is PolygonPresetKind {
  return Object.hasOwn(POLYGON_PRESETS, kind);
}

/** 初期形の頂点の写し（Project へ入れる値を定数と共有しない）。 */
export function polygonPresetPoints(kind: PolygonPresetKind): Point[] {
  return POLYGON_PRESETS[kind].points.map((p) => ({ x: p.x, y: p.y }));
}

/** 部品パレット・お気に入りのアイコン用に、初期形を箱へ当てはめた `points` 属性。 */
export function polygonPresetIcon(
  kind: PolygonPresetKind,
  box: { x: number; y: number; width: number; height: number },
): string {
  return POLYGON_PRESETS[kind].points
    .map((p) => `${box.x + p.x * box.width},${box.y + p.y * box.height}`)
    .join(" ");
}
