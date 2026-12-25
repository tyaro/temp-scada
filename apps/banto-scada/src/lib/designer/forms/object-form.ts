import { isTextArgumentChoice, textArgumentPatch } from "./text-argument";
import type { SymbolSwapPlan } from "../../symbol-text";
import { parseTableBatch } from "./table-batch";
import { parseTableCellStates } from "./table-cell-states";
import { parseLineArrow } from "../../line-arrow";
import { normalizeTextNewlines } from "../../text-content";
import { isEquipmentPropertyField } from "../../equipment-property";
import { isStateSlotType, type EquipmentSlot } from "../../equipment";
import type { EditCommand, ObjectPatch } from "../../editor";
import {
  parsePoints,
  type ClockFormat,
  type NavTarget,
  type ScreenObject,
} from "../../project";
import { parseLineStyle } from "../../line-style";
import { parsePolygonVertexText } from "../../polygon-frame";
import { CLOCK_FORMATS } from "../../clock-format";
import { ALARM_LIMIT_KEYS, type AlarmLimitKey } from "../../alarms";
import { parseNumericProperty } from "../numeric-properties";
import {
  buildTableCells,
  parseTableColors,
  parseTableFormats,
  parseTableSlots,
  parseTableTags,
  parseTableText,
  parseTableWeights,
} from "../../table";

export interface ObjectFormContext {
  screenId: string;
  readSlots?: readonly EquipmentSlot[];
  definition: boolean;
  selected: ScreenObject | undefined;
  /** 差し替えの確認（`SymbolSwapPreview`）で見せた計画。消える文言を確かめていなければ無い。 */
  symbolSwap?: string;
}
export function objectFormCommand(
  data: Pick<FormData, "get" | "has">,
  context: ObjectFormContext,
): EditCommand {
  const selected = context.selected;
  if (!selected) throw new Error("選択した図形が見つかりません");
  const patch: ObjectPatch = {
    name: String(data.get("name") ?? ""),
    x: Number(data.get("x")),
    y: Number(data.get("y")),
    rotation: parseNumericProperty(String(data.get("rotation") ?? "")),
    opacity: parseNumericProperty(String(data.get("opacity") ?? "")) / 100,
    ...(data.has("colorAlpha")
      ? {
          colorAlpha:
            parseNumericProperty(String(data.get("colorAlpha"))) / 100,
        }
      : {}),
    ...(data.has("fill") ? { fill: String(data.get("fill")) } : {}),
  };
  if ("width" in selected) {
    patch.width = Number(data.get("width"));
    patch.height = Number(data.get("height"));
  }
  if (selected.shape.type === "text") {
    patch.text = normalizeTextNewlines(String(data.get("text")));
    if (data.has("translatedText"))
      patch.translatedText = String(data.get("translatedText"));
    const fontWeight = String(data.get("fontWeight")),
      align = String(data.get("textAlign")),
      wrap = data.has("textWrap")
        ? String(data.get("textWrap"))
        : (selected.shape.style.wrap ?? "none");
    if (
      !["normal", "bold"].includes(fontWeight) ||
      !["left", "center", "right"].includes(align) ||
      !["none", "word"].includes(wrap)
    )
      throw new Error("文字書式を選択してください。");
    patch.textStyle = {
      fontSize: parseNumericProperty(String(data.get("fontSize") ?? "")),
      fontWeight: fontWeight as "normal" | "bold",
      align: align as "left" | "center" | "right",
      ...(wrap === "word" || selected.shape.style.wrap === "none"
        ? { wrap: wrap as "none" | "word" }
        : {}),
    };
    if (context.definition && data.has("slotName")) {
      const slotName = String(data.get("slotName") ?? "");
      if (slotName.startsWith("@")) {
        const field = slotName.slice(1);
        if (!isEquipmentPropertyField(field))
          throw new Error("機器情報の表示項目を選択してください");
        patch.equipmentProperty = { field };
        patch.slotBinding = null;
      } else {
        patch.equipmentProperty = null;
        patch.slotBinding =
          slotName && !isTextArgumentChoice(slotName) ? { slotName } : null;
      }
      Object.assign(
        patch,
        textArgumentPatch(
          slotName,
          String(data.get("textArgumentName") ?? ""),
          selected,
        ),
      );
      // 押すとその場で書く（#312 W1a）は slot を表示元にしたときだけ。外したら外す。
      patch.press =
        slotName &&
        !slotName.startsWith("@") &&
        !isTextArgumentChoice(slotName) &&
        data.get("pressWrite") === "write"
          ? "write"
          : null;
      if (
        selected.shape.stateColors &&
        !context.readSlots?.some(
          (slot) => slot.name === slotName && isStateSlotType(slot.type),
        )
      )
        patch.stateColors = null;
    }
    if (!context.definition) {
      const externalName = String(data.get("externalName") ?? "");
      patch.binding = externalName === "" ? null : { externalName };
    }
  }
  if (selected.shape.type === "level") {
    const direction = String(data.get("levelDirection") ?? "");
    if (direction !== "up" && direction !== "right")
      throw new Error("液位の向きを選択してください。");
    const min = parseNumericProperty(String(data.get("levelMin") ?? ""));
    const max = parseNumericProperty(String(data.get("levelMax") ?? ""));
    if (!(min < max))
      throw new Error("液位の下限は上限より小さくしてください。");
    const background =
      data.get("levelBackgroundMode") === "color"
        ? String(data.get("levelBackground") ?? "")
        : "";
    patch.level = {
      direction,
      min,
      max,
      ...(background ? { background } : {}),
    };
    if (context.definition && data.has("slotName")) {
      const slotName = String(data.get("slotName") ?? "");
      patch.slotBinding = slotName ? { slotName } : null;
    }
    if (!context.definition) {
      const externalName = String(data.get("externalName") ?? "");
      patch.binding = externalName === "" ? null : { externalName };
    }
  }
  if (selected.shape.type === "clock") {
    const format = String(data.get("clockFormat") ?? ""),
      fontWeight = String(data.get("clockFontWeight") ?? ""),
      align = String(data.get("clockAlign") ?? "");
    if (!(CLOCK_FORMATS as readonly string[]).includes(format))
      throw new Error("時計の表示を選択してください。");
    if (
      (fontWeight !== "normal" && fontWeight !== "bold") ||
      (align !== "left" && align !== "center" && align !== "right")
    )
      throw new Error("時計の文字書式を選択してください。");
    const fontSize = parseNumericProperty(
      String(data.get("clockFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error("時計の文字サイズは0より大きく512以下にしてください。");
    patch.clock = {
      format: format as ClockFormat,
      ...(data.get("clockSeconds") === "on" ? { seconds: true as const } : {}),
      style: { fontSize, fontWeight, align },
    };
  }
  if (selected.shape.type === "switch") {
    const slotName = String(data.get("switchSlot") ?? ""),
      direction = String(data.get("switchDirection") ?? ""),
      fontWeight = String(data.get("switchFontWeight") ?? "");
    if (
      !context.readSlots?.some(
        (slot) => slot.name === slotName && isStateSlotType(slot.type),
      )
    )
      throw new Error(
        "切替スイッチのslotはboolかstateの読取slotから選んでください。",
      );
    if (direction !== "row" && direction !== "column")
      throw new Error("切替スイッチの並びを選択してください。");
    if (fontWeight !== "normal" && fontWeight !== "bold")
      throw new Error("切替スイッチの文字の太さを選択してください。");
    const fontSize = parseNumericProperty(
      String(data.get("switchFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error(
        "切替スイッチの文字サイズは0より大きく512以下にしてください。",
      );
    patch.switchShape = {
      slotBinding: { slotName },
      direction,
      style: { fontSize, fontWeight },
    };
  }
  if (selected.shape.type === "table") {
    const texts = parseTableText(String(data.get("tableText") ?? ""));
    const rows = texts.length,
      columns = texts[0].length;
    const fontWeight = String(data.get("tableFontWeight") ?? ""),
      align = String(data.get("tableAlign") ?? "");
    if (
      (fontWeight !== "normal" && fontWeight !== "bold") ||
      (align !== "left" && align !== "center" && align !== "right")
    )
      throw new Error("表の文字書式を選択してください。");
    const fontSize = parseNumericProperty(
      String(data.get("tableFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error("表の文字サイズは0より大きく512以下にしてください。");
    let border: { color: string; width: number } | undefined;
    if (data.get("tableBorderMode") === "line") {
      const width = parseNumericProperty(
        String(data.get("tableBorderWidth") ?? ""),
      );
      if (!(width > 0 && width <= 32))
        throw new Error("表の罫線の太さは0より大きく32以下にしてください。");
      border = { color: String(data.get("tableBorderColor") ?? ""), width };
    }
    const background =
      data.get("tableBackgroundMode") === "color"
        ? String(data.get("tableBackground") ?? "")
        : "";
    patch.table = {
      columns: parseTableWeights(
        String(data.get("tableColumns") ?? ""),
        columns,
        "列幅の比",
      ),
      rows: parseTableWeights(
        String(data.get("tableRows") ?? ""),
        rows,
        "行の高さの比",
      ),
      cells: buildTableCells(
        texts,
        parseTableColors(
          String(data.get("tableFills") ?? ""),
          rows,
          columns,
          "セルの塗り",
        ),
        parseTableColors(
          String(data.get("tableColors") ?? ""),
          rows,
          columns,
          "セルの文字色",
        ),
        // Symbol 定義の表のセルはタグの代わりに宣言済みの読取 slot に結合する。
        context.definition
          ? []
          : parseTableTags(String(data.get("tableTags") ?? ""), rows, columns),
        parseTableFormats(
          String(data.get("tableFormats") ?? ""),
          rows,
          columns,
        ),
        context.definition
          ? {
              slots: parseTableSlots(
                String(data.get("tableSlots") ?? ""),
                rows,
                columns,
                (context.readSlots ?? []).map((slot) => slot.name),
              ),
              unknownColors: parseTableColors(
                String(data.get("tableUnknownColors") ?? ""),
                rows,
                columns,
                "セルの取得不能の色",
              ),
              isStateSlot: (slotName) =>
                context.readSlots?.some(
                  (slot) =>
                    slot.name === slotName && isStateSlotType(slot.type),
                ) ?? false,
            }
          : undefined,

        parseTableCellStates(data, rows, columns, context.definition),
      ),
      style: { fontSize, fontWeight, align },
      ...(border ? { border } : {}),
      ...(background ? { background } : {}),
      // 行の選択と一括の操作（#312 W4b）。Symbol 定義の表には持たせない。
      ...(context.definition ? {} : parseTableBatch(data, columns)),
    };
  }
  if (selected.shape.type === "symbol") {
    patch.symbolId = String(data.get("symbolId"));
    if (context.symbolSwap && patch.symbolId !== selected.shape.symbolId) {
      const plan = JSON.parse(context.symbolSwap) as SymbolSwapPlan;
      if (plan.to === patch.symbolId) patch.symbolSwap = plan;
    }
    if (!context.definition && data.has("equipmentId"))
      patch.equipmentId = String(data.get("equipmentId") ?? "") || null;
  }
  if (selected.shape.type === "screenView")
    patch.sourceScreenId = String(data.get("sourceScreenId"));
  if (selected.shape.type === "trend")
    patch.trendId = String(data.get("trendId"));
  if (selected.shape.type === "alarmBadge") {
    const [alarmId, limit, ...rest] = String(
      data.get("alarmBadgeTarget") ?? "",
    ).split(":");
    if (
      !alarmId ||
      rest.length ||
      (limit !== undefined &&
        !(ALARM_LIMIT_KEYS as readonly string[]).includes(limit))
    )
      throw new Error("警報の小札が指す警報を選択してください。");
    const fontWeight = String(data.get("alarmBadgeFontWeight") ?? "");
    if (fontWeight !== "normal" && fontWeight !== "bold")
      throw new Error("警報の小札の文字の太さを選択してください。");
    const fontSize = parseNumericProperty(
      String(data.get("alarmBadgeFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error(
        "警報の小札の文字サイズは0より大きく512以下にしてください。",
      );
    patch.alarmBadge = {
      alarmId,
      ...(limit ? { limit: limit as AlarmLimitKey } : {}),
      text: normalizeTextNewlines(
        String(data.get("alarmBadgeText") ?? ""),
      ).replace(/\n/g, " "),
      style: { fontSize, fontWeight },
    };
  }
  if (selected.shape.type === "alarmBanner") {
    const fontWeight = String(data.get("alarmBannerFontWeight") ?? "");
    if (fontWeight !== "normal" && fontWeight !== "bold")
      throw new Error("警報の帯の文字の太さを選択してください。");
    const fontSize = parseNumericProperty(
      String(data.get("alarmBannerFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error(
        "警報の帯の文字サイズは0より大きく512以下にしてください。",
      );
    patch.alarmBanner = { style: { fontSize, fontWeight } };
  }
  if (selected.shape.type === "eventList") {
    const fontSize = parseNumericProperty(
      String(data.get("eventListFontSize") ?? ""),
    );
    if (!(fontSize > 0 && fontSize <= 512))
      throw new Error(
        "警報の一覧の文字サイズは0より大きく512以下にしてください。",
      );
    const line = (name: string) =>
      normalizeTextNewlines(String(data.get(name) ?? ""))
        .replace(/\n/g, " ")
        .trim();
    patch.eventList = {
      title: line("eventListTitle"),
      translatedTitle: line("eventListTranslatedTitle"),
      fontSize,
    };
  }
  if (selected.shape.type === "navButton") {
    const targetValue = String(data.get("navTarget") ?? "");
    const target: NavTarget | undefined =
      targetValue === "back" ||
      targetValue === "forward" ||
      targetValue === "alarmList" ||
      targetValue === "operationList" ||
      targetValue === "silenceBuzzer" ||
      targetValue === "print" ||
      targetValue === "nextPage" ||
      targetValue === "previousPage"
        ? { kind: targetValue }
        : targetValue.startsWith("screen:")
          ? { kind: "screen", screenId: targetValue.slice("screen:".length) }
          : targetValue === ""
            ? undefined
            : (() => {
                throw new Error("画面切替ボタンの行き先を選択してください。");
              })();
    const current = data.get("navCurrentMode") === "color";
    patch.navButton = {
      ...(target ? { target } : {}),
      label: normalizeTextNewlines(String(data.get("navLabel") ?? "")).replace(
        /\n/g,
        " ",
      ),
      fontSize: parseNumericProperty(String(data.get("navFontSize") ?? "")),
      fill: String(data.get("navFill") ?? ""),
      textColor: String(data.get("navTextColor") ?? ""),
      ...(current
        ? {
            currentFill: String(data.get("navCurrentFill") ?? ""),
            currentTextColor: String(data.get("navCurrentTextColor") ?? ""),
          }
        : {}),
    };
  }
  if (selected.shape.type === "pageList") {
    const text = (name: string) => String(data.get(name) ?? "");
    patch.pageList = {
      columns: parseNumericProperty(text("pageListColumns")),
      gap: parseNumericProperty(text("pageListGap")),
      fontSize: parseNumericProperty(text("pageListFontSize")),
      fill: text("pageListFill"),
      textColor: text("pageListTextColor"),
      ...(data.get("pageListCurrentMode") === "color"
        ? {
            currentFill: text("pageListCurrentFill"),
            currentTextColor: text("pageListCurrentTextColor"),
          }
        : {}),
    };
  }
  if (selected.shape.type === "polyline") {
    patch.lineStyle = parseLineStyle(data.get("lineStyle"));
    patch.points = parsePoints(String(data.get("points")));
    patch.strokeWidth = Number(data.get("strokeWidth"));
    patch.arrow = parseLineArrow(data.get("arrow"));
  }
  if (selected.shape.type === "polygon" && "width" in selected) {
    const vertices = parsePolygonVertexText(String(data.get("points")), {
      ...selected,
      shape: selected.shape,
    });
    if (vertices) patch.polygonVertices = vertices;
  }
  return {
    type: "update",
    screenId: context.screenId,
    objectId: selected.id,
    patch,
  };
}
export function acknowledgeObjectForm(
  form: HTMLFormElement,
  name: string,
  text?: string,
) {
  const textarea = form.elements.namedItem("text");
  if (text !== undefined && textarea instanceof HTMLTextAreaElement)
    textarea.value = text;
  const input = form.elements.namedItem("name");
  if (input instanceof HTMLInputElement) input.value = name;
}
