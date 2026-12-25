import {
  getBounds,
  isAreaShape,
  type Project,
  type Screen,
  type SymbolDefinition,
} from "../project";
import { canvasColors } from "../canvas-colors";
import { builtinDefinition } from "../builtin-symbols";
import type {
  ObjectCommand,
  ObjectCreationCommand,
  ScreenViewPlacementCommand,
} from "./commands";
import { newId, centerObject } from "./model-helpers";
import { isStateSlotType } from "../equipment";
import { newAlarmBadgeShape } from "../alarm-badge";
import { newAlarmBannerShape } from "../alarm-banner";
import { newEventListShape } from "../event-list";
import {
  isLabeledRectanglePreset,
  isRectangleFormPreset,
  RECTANGLE_FORM_PRESETS,
  isPolygonPreset,
  polygonPresetPoints,
  presetInitialLabel,
  presetSize,
} from "../polygon-presets";
import {
  SHAPE_LABEL_DEFAULT_STYLE,
  defaultShapeLabelColor,
} from "../shape-label";

/** 新しく置くトレンドの大きさ。 */
export const TREND_SIZE = { width: 320, height: 120 };

export function applyScreenViewPlacement(
  screen: Screen | SymbolDefinition,
  command: ScreenViewPlacementCommand,
  definitionId?: string,
): void {
  if (definitionId) throw new Error("Symbol定義には画面を埋め込めません。");
  screen.objects.push({
    id: newId(),
    order: Math.max(-1, ...screen.objects.map((o) => o.order)) + 1,
    rotation: 0,
    ...command.frame,
    shape: {
      type: "screenView",
      screenId: command.sourceScreenId,
      fit: "contain",
    },
  });
}

export function applyObjectCreation(
  next: Project,
  screen: Screen | SymbolDefinition,
  command: ObjectCreationCommand,
  definitionId: string | undefined,
  targetScreen: Screen | undefined,
): void {
  const base = {
    id: newId(),
    order: Math.max(-1, ...screen.objects.map((o) => o.order)) + 1,
    rotation: 0,
    x: 40,
    y: 40,
    fill: canvasColors(definitionId ? "#0b1220" : targetScreen!.background)[
      command.type === "add" &&
      (command.kind === "text" ||
        command.kind === "table" ||
        command.kind === "clock" ||
        command.kind === "switch")
        ? "newText"
        : "newShape"
    ],
  };
  if (command.type === "add-symbol") {
    if (definitionId)
      throw new Error("Symbol 定義の入れ子には対応していません");
    const definition = builtinDefinition(command.template);
    if (!next.symbols.some((s) => s.id === definition.id))
      next.symbols.push(JSON.parse(JSON.stringify(definition)));
    screen.objects.push({
      ...base,
      width: definition.width,
      height: definition.height,
      shape: {
        type: "symbol",
        colorMode: "monochrome",
        symbolId: definition.id,
      },
    });
  } else if (command.kind === "line" || command.kind === "pipe") {
    screen.objects.push({
      ...base,
      shape: {
        type: "polyline",
        points:
          command.kind === "line"
            ? [
                { x: 0, y: 0 },
                { x: 180, y: 0 },
              ]
            : [
                { x: 0, y: 0 },
                { x: 120, y: 0 },
                { x: 120, y: 100 },
                { x: 240, y: 100 },
              ],
        strokeWidth: command.kind === "line" ? 2 : 8,
        arrow: "none",
      },
    });
  } else if (command.kind === "clock") {
    screen.objects.push({
      ...base,
      width: 220,
      height: 32,
      shape: {
        type: "clock",
        format: "dateTime",
        style: { fontSize: 18, fontWeight: "normal", align: "left" },
      },
    });
  } else if (command.kind === "switch") {
    // #312 W2a: Symbol 定義の中だけ。最初の bool・state の読取 slot を指して置く。
    const definition = next.symbols.find((s) => s.id === definitionId);
    if (!definition)
      throw new Error("切替スイッチは共有定義の中だけに置けます");
    const slot = definition.readSlots?.find((slot) =>
      isStateSlotType(slot.type),
    );
    if (!slot)
      throw new Error(
        "切替スイッチを置く前に、boolかstateの読取slotを宣言してください",
      );
    screen.objects.push({
      ...base,
      width: 160,
      height: 32,
      shape: {
        type: "switch",
        slotBinding: { slotName: slot.name },
        direction: "row",
        style: { fontSize: 12, fontWeight: "normal" },
      },
    });
  } else if (command.kind === "table") {
    screen.objects.push({
      ...base,
      width: 240,
      height: 90,
      shape: {
        type: "table",
        columns: [1, 1, 1],
        rows: [1, 1, 1],
        cells: [
          [{ text: "項目" }, { text: "SV" }, { text: "PV" }],
          [{ text: "" }, { text: "" }, { text: "" }],
          [{ text: "" }, { text: "" }, { text: "" }],
        ],
        style: { fontSize: 14, fontWeight: "normal", align: "center" },
        border: { color: "#94a3b8", width: 1 },
      },
    });
  } else if (command.kind === "alarmBadge") {
    if (definitionId) throw new Error("Symbol定義には警報の小札を置けません");
    // 色は状態ごとに部品で固定する。root の `fill` を持たない。
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      width: 48,
      height: 24,
      shape: newAlarmBadgeShape(next),
    });
  } else if (command.kind === "alarmBanner") {
    if (definitionId) throw new Error("Symbol定義には警報の帯を置けません");
    // 色は状態ごとに部品で固定する。root の `fill` を持たない。
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      width: 480,
      height: 28,
      shape: newAlarmBannerShape(),
    });
  } else if (command.kind === "eventList") {
    if (definitionId) throw new Error("Symbol定義には警報の一覧を置けません");
    // 色は部品で固定する。root の `fill` を持たない。
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      width: 640,
      height: 240,
      shape: newEventListShape(),
    });
  } else if (command.kind === "trend") {
    if (definitionId) throw new Error("Symbol定義にはトレンドを置けません");
    // 最初の定義を指して置き、Inspector で選び直す（警報の小札と同じ）。
    const definition = next.trends?.[0];
    if (!definition)
      throw new Error("トレンドを置く前に、トレンドの定義を作成してください");
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      ...TREND_SIZE,
      shape: { type: "trend", trendId: definition.id },
    });
  } else if (command.kind === "navButton") {
    if (definitionId)
      throw new Error("Symbol定義には画面切替ボタンを置けません");
    // Root `fill` is not part of a nav button; its colors live in the shape.
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      width: 140,
      height: 40,
      shape: {
        type: "navButton",
        label: "画面切替",
        fontSize: 16,
        fill: "#334155",
        textColor: "#f8fafc",
        currentFill: "#0ea5e9",
        currentTextColor: "#0f172a",
      },
    });
  } else if (command.kind === "pageList") {
    if (definitionId) throw new Error("Symbol定義には画面の一覧を置けません");
    screen.objects.push({
      id: base.id,
      order: base.order,
      rotation: 0,
      x: base.x,
      y: base.y,
      width: 480,
      height: 90,
      shape: {
        type: "pageList",
        screenIds: [],
        columns: 3,
        gap: 8,
        fontSize: 16,
        fill: "#334155",
        textColor: "#f8fafc",
        currentFill: "#0ea5e9",
        currentTextColor: "#0f172a",
      },
    });
  } else if (command.kind === "level") {
    screen.objects.push({
      ...base,
      width: 40,
      height: 120,
      shape: {
        type: "level",
        direction: "up",
        min: 0,
        max: 100,
        background: "#1e293b",
      },
    });
  } else {
    const size = presetSize(command.kind);
    const preset = isRectangleFormPreset(command.kind)
      ? RECTANGLE_FORM_PRESETS[command.kind]
      : undefined;
    const paint = {
      fill: {
        enabled: true,
        paint: { type: "solid" as const, color: base.fill, alpha: 1 },
      },
      stroke: preset?.stroke ? { ...preset.stroke } : null,
    };
    // 論理図の記号の初期の文字（NOT・S／R・T）。色は塗りに対する既定と同じ規則で決める。
    const initial = presetInitialLabel(command.kind);
    const label = initial && {
      text: initial.text,
      style: {
        ...SHAPE_LABEL_DEFAULT_STYLE,
        align: initial.align,
        ...(initial.fontSize === undefined
          ? {}
          : { fontSize: initial.fontSize }),
      },
      color: defaultShapeLabelColor(
        paint,
        undefined,
        definitionId ? "#0b1220" : targetScreen!.background,
      ),
    };
    screen.objects.push({
      ...base,
      width: size.width,
      height: command.kind === "text" ? 40 : size.height,
      shape:
        command.kind === "text"
          ? {
              type: "text",
              text: "テキスト",
              style: { fontSize: 22.4, fontWeight: "normal", align: "left" },
            }
          : {
              ...(isPolygonPreset(command.kind)
                ? {
                    type: "polygon" as const,
                    // 初期形（三角形・台形・ひし形・行き先の札・論理図の記号）。頂点は枠に対する割合。
                    points: polygonPresetPoints(command.kind),
                  }
                : isRectangleFormPreset(command.kind)
                  ? {
                      type: "rectangle" as const,
                      form: { ...RECTANGLE_FORM_PRESETS[command.kind].form },
                    }
                  : {
                      type: isLabeledRectanglePreset(command.kind)
                        ? ("rectangle" as const)
                        : command.kind,
                    }),
              paint,
              ...(label ? { label } : {}),
            },
    });
  }
  if (definitionId) {
    const added = screen.objects.at(-1)!;
    added.x = screen.width * 0.1;
    added.y = screen.height * 0.1;
    if ("width" in added) {
      added.width = Math.min(added.width, screen.width * 0.6);
      added.height = Math.min(added.height, screen.height * 0.6);
    } else {
      const bounds = getBounds(added);
      const scale = Math.min(
        1,
        (screen.width * 0.6) / bounds.width,
        (screen.height * 0.6) / bounds.height,
      );
      added.shape.points = added.shape.points.map((p) => ({
        x: p.x * scale,
        y: p.y * scale,
      }));
    }
  }
  const added = screen.objects.at(-1)!;
  if (isAreaShape(added.shape)) delete added.fill;
  centerObject(added, command.center);
}

/**
 * 作図した線を置く（#306 E4）。頂点は world で受け、始点を配置の位置にする。色・太さ・矢印は
 * 「線を追加」と同じ既定。接続は確定の追従（`followProjectConnections`）と検査が受け持つ。
 */
export function applyPolylineDrawing(
  screen: Screen | SymbolDefinition,
  command: Extract<ObjectCommand, { type: "add-polyline" }>,
  definitionId: string | undefined,
  targetScreen: Screen | undefined,
): void {
  if (command.kind !== "line" && command.kind !== "pipe")
    throw new Error("線か配管を選んでください");
  const points = command.points;
  if (
    !Array.isArray(points) ||
    points.length < 2 ||
    points.some((p) => !p || !Number.isFinite(p.x) || !Number.isFinite(p.y)) ||
    points.every((p) => p.x === points[0].x && p.y === points[0].y)
  )
    throw new Error("線には異なる2点以上の頂点が必要です");
  const connections = command.connections ?? {};
  if ((connections.start || connections.end) && definitionId)
    throw new Error("Symbol定義内の配管接続には対応していません");
  const origin = points[0];
  screen.objects.push({
    id: newId(),
    order: Math.max(-1, ...screen.objects.map((o) => o.order)) + 1,
    rotation: 0,
    x: origin.x,
    y: origin.y,
    fill: canvasColors(definitionId ? "#0b1220" : targetScreen!.background)
      .newShape,
    shape: {
      type: "polyline",
      points: points.map((p) => ({ x: p.x - origin.x, y: p.y - origin.y })),
      strokeWidth: command.kind === "line" ? 2 : 8,
      arrow: "none",
      ...(connections.start || connections.end
        ? {
            connections: {
              ...(connections.start
                ? { start: structuredClone(connections.start) }
                : {}),
              ...(connections.end
                ? { end: structuredClone(connections.end) }
                : {}),
            },
          }
        : {}),
    },
  });
}
