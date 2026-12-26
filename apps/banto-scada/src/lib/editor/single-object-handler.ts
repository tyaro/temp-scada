import {
  projectTranslation,
  registerStateTranslations,
} from "../screen-localization";
import {
  connectedVertex,
  normalizeEndpointConnection,
  remapConnections,
} from "../connections";
import { normalizeTextNewlines } from "../text-content";
import { reorderUnit } from "./group-handler";
import {
  isAreaShape,
  type Project,
  type Screen,
  type SymbolDefinition,
} from "../project";
import { normalizeRotation, replaceRotatedVertex } from "../rotation";
import { setFlip } from "../flip";
import { reframedPolygonVertex, reframePolygon } from "../polygon-frame";
import { setLineStyle } from "../line-style";
import { parseLineArrow } from "../line-arrow";
import { validateLevelShape } from "../level";
import { validateTableShape } from "../table";
import { validateClockShape } from "../clock-format";
import { validateAlarmBadgeTarget } from "../alarm-badge";
import { validateNavButtonShape } from "../nav-button";
import { validatePageListShape } from "../page-list";
import { parseShapeLabel } from "../shape-label";
import { detachTextArgument } from "../symbol-text";
import {
  applyTextValues,
  assertFixedText,
  attachTextArgument,
  swapSymbol,
} from "./text-argument-handler";
import type { SingleObjectCommand } from "./commands";
import { newId, copySymbol } from "./model-helpers";
import { isImageEditCommand, applyImageEdit } from "./image-handler";
import { eventListContent, eventListTableId } from "../event-list";
import { unhandledCommand } from "./unhandled-command";

/** The caller checked locks; the existing object lookup precedes every single-object edit. */
export function applySingleObjectCommand(
  next: Project,
  screen: Screen | SymbolDefinition,
  command: SingleObjectCommand,
  definitionId?: string,
): "finish" | "unchanged" {
  const index = screen.objects.findIndex((o) => o.id === command.objectId);
  if (index < 0) throw new Error("図形が見つかりません");
  if (isImageEditCommand(command)) {
    applyImageEdit(next, screen.objects[index], command);
  } else if (command.type === "set-line-connection") {
    const object = screen.objects[index];
    if (definitionId || object.shape.type !== "polyline")
      throw new Error("画面上の配管だけを接続できます");
    if (command.endpoint !== "start" && command.endpoint !== "end")
      throw new Error("始点または終点を選んでください");
    if (
      command.connection !== null &&
      (!command.connection ||
        typeof command.connection !== "object" ||
        Array.isArray(command.connection))
    )
      throw new Error("接続先の指定が不正です");
    const connections = { ...object.shape.connections };
    if (command.connection === null) delete connections[command.endpoint];
    else
      connections[command.endpoint] = normalizeEndpointConnection(
        structuredClone(command.connection),
      );
    if (connections.start || connections.end)
      object.shape.connections = connections;
    else delete object.shape.connections;
  } else if (command.type === "make-trend-unique") {
    const object = screen.objects[index];
    if (definitionId || object.shape.type !== "trend")
      throw Error("画面上のトレンドだけ独立できます");
    const row = next.trends?.find(
      (row) => object.shape.type === "trend" && row.id === object.shape.trendId,
    );
    if (!row) throw Error("トレンド定義が見つかりません");
    const copy = {
      ...row,
      id: newId(),
      pens: row.pens.map((pen) => ({ ...pen, id: newId() })),
    };
    next.trends = [...(next.trends ?? []), copy];
    object.shape.trendId = copy.id;
  } else if (command.type === "make-symbol-unique") {
    const object = screen.objects[index];
    if (definitionId || object.shape.type !== "symbol")
      throw new Error("画面上の Symbol 配置だけを独立コピーできます");
    const id = object.shape.symbolId;
    const definition = next.symbols.find((item) => item.id === id);
    if (!definition) throw new Error("Symbol 定義が見つかりません");
    const copy = copySymbol(definition);
    next.symbols.push(copy);
    object.shape.symbolId = copy.id;
  } else if (command.type === "move-vertex") {
    const shape = screen.objects[index].shape;
    const target = screen.objects[index];
    if ("width" in target && target.shape.type === "polygon") {
      const frame = reframedPolygonVertex(
        { ...target, shape: target.shape },
        command.index,
        command.point,
      );
      if (!frame.ok) throw new Error(frame.reason);
      target.x = frame.object.x;
      target.y = frame.object.y;
      target.width = frame.object.width;
      target.height = frame.object.height;
      target.shape.points = frame.object.shape.points;
      return "finish";
    }
    if (shape.type !== "polyline")
      throw new Error("折れ線と多角形の頂点だけを移動できます");
    if (
      !Number.isInteger(command.index) ||
      command.index < 0 ||
      command.index >= shape.points.length
    )
      throw new Error("頂点が見つかりません");
    const object = screen.objects[index];
    if (object.shape.type !== "polyline")
      throw new Error("折れ線だけを編集できます");
    if (connectedVertex(object, command.index))
      throw new Error(
        "接続中の端点は直接移動できません。先に接続を解除してください。",
      );
    const geometry = replaceRotatedVertex(
      object as typeof object & { shape: typeof shape },
      command.index,
      command.point,
    );
    object.x = geometry.x;
    object.y = geometry.y;
    shape.points = geometry.points;
  } else if (command.type === "duplicate") {
    const copy = JSON.parse(JSON.stringify(screen.objects[index]));
    copy.id = newId();
    remapConnections(copy, new Map([[screen.objects[index].id, copy.id]]));
    copy.x += 20;
    copy.y += 20;
    copy.order = Math.max(-1, ...screen.objects.map((o) => o.order)) + 1;
    screen.objects.push(copy);
  } else if (command.type === "reorder") {
    return reorderUnit(screen, command.objectId, command.direction);
  } else if (command.type === "remove") screen.objects.splice(index, 1);
  else if (command.type === "update") {
    const {
      name,
      text,
      translatedText,
      translatedLabel,
      binding,
      slotBinding,
      equipmentProperty,
      press,
      stateColors,
      format,
      boolDisplay,
      stateDisplay,
      alarmColor,
      level,
      table,
      clock,
      switchShape,
      navButton,
      pageList,
      pageListScreens,
      alarmBadge,
      alarmBanner,
      eventList,
      eventListSource,
      eventListColumns,
      eventListAck,
      eventListTable,
      stateColor,
      tagColor,
      label,
      symbolId,
      symbolSwap,
      textValues,
      textArgument,
      equipmentId,
      sourceScreenId,
      trendId,
      colorMode,
      paint,
      rectangleForm,
      rotation,
      flipX,
      flipY,
      opacity,
      colorAlpha,
      fontSize,
      textStyle,
      points,
      polygonVertices,
      strokeWidth,
      lineStyle,
      arrow,
      ...geometry
    } = command.patch;
    const object = screen.objects[index];
    if (polygonVertices !== undefined) {
      if (!("width" in object) || object.shape.type !== "polygon")
        throw new Error("多角形以外に多角形の頂点は設定できません");
      // 頂点の欄は今の枠を原点に書くので、同じ確定で枠を変える入力とは組み合わせない。
      if (
        (["x", "y", "width", "height"] as const).some(
          (key) => geometry[key] !== undefined && geometry[key] !== object[key],
        )
      )
        throw new Error("多角形の頂点と位置・サイズは別々に適用してください。");
      const frame = reframePolygon(
        { ...object, shape: object.shape },
        polygonVertices,
      );
      if (!frame.ok) throw new Error(frame.reason);
      geometry.x = frame.x;
      geometry.y = frame.y;
      geometry.width = frame.width;
      geometry.height = frame.height;
      object.shape.points = frame.points;
    }
    if (
      (object.shape.type === "image" ||
        object.shape.type === "screenView" ||
        object.shape.type === "navButton" ||
        object.shape.type === "pageList" ||
        object.shape.type === "alarmBadge" ||
        object.shape.type === "alarmBanner" ||
        object.shape.type === "eventList" ||
        object.shape.type === "trend" ||
        isAreaShape(object.shape)) &&
      (geometry.fill !== undefined || colorAlpha !== undefined)
    )
      throw new Error(
        "画像の色は原本、矩形・楕円の色は塗り設定で編集してください。",
      );
    Object.assign(object, geometry);
    if (colorAlpha !== undefined) {
      if (!Number.isFinite(colorAlpha) || colorAlpha < 0 || colorAlpha > 1)
        throw new Error("色の不透明度は0〜100%で入力してください。");
      if ((object.colorAlpha ?? 1) !== colorAlpha)
        object.colorAlpha = colorAlpha;
    }
    if (opacity !== undefined) {
      if (!Number.isFinite(opacity) || opacity < 0 || opacity > 1)
        throw new Error("不透明度は0〜100%で入力してください。");
      // Preserve explicit default values, and avoid creating history for omitted defaults.
      if ((object.opacity ?? 1) !== opacity) object.opacity = opacity;
    }
    if (rotation !== undefined) object.rotation = normalizeRotation(rotation);
    if (flipX !== undefined) setFlip(object, "flipX", flipX);
    if (flipY !== undefined) setFlip(object, "flipY", flipY);
    if (name !== undefined) {
      if (name !== null && typeof name !== "string")
        throw new Error("配置名は文字列にしてください");
      const normalized = name?.trim() ?? "";
      if (normalized) object.name = normalized;
      else delete object.name;
    }
    if (paint !== undefined) {
      if (!isAreaShape(object.shape))
        throw new Error("塗りと枠線は矩形と楕円にだけ設定できます");
      object.shape.paint = structuredClone(paint);
    }
    if (rectangleForm !== undefined) {
      if (object.shape.type !== "rectangle")
        throw new Error("形は矩形にだけ設定できます");
      if (rectangleForm === null) delete object.shape.form;
      else object.shape.form = structuredClone(rectangleForm);
    }
    if (colorMode !== undefined) {
      if (object.shape.type !== "symbol" || definitionId)
        throw new Error("色の使い方は画面のSymbol配置にだけ設定できます");
      if (colorMode !== "monochrome" && colorMode !== "definition")
        throw new Error("Symbolの色の使い方が不正です");
      object.shape.colorMode = colorMode;
    }
    if (sourceScreenId !== undefined) {
      if (definitionId || object.shape.type !== "screenView")
        throw new Error("参照画面は埋込配置にだけ設定できます。");
      object.shape.screenId = sourceScreenId;
    }
    if (trendId !== undefined) {
      if (definitionId || object.shape.type !== "trend")
        throw Error("画面上のトレンドだけ参照を変更できます");
      object.shape.trendId = trendId;
    }
    if (equipmentId !== undefined) {
      if (definitionId || object.shape.type !== "symbol")
        throw new Error("機器は画面上のSymbol配置だけに関連付けできます");
      if (equipmentId === null) delete object.shape.equipmentId;
      else object.shape.equipmentId = equipmentId;
    }
    if (symbolId !== undefined) {
      if (definitionId || object.shape.type !== "symbol")
        throw new Error("参照先は画面上の Symbol 配置にだけ設定できます");
      if (!next.symbols.some((item) => item.id === symbolId))
        throw new Error("Symbol 定義が見つかりません");
      swapSymbol(next, object, symbolId, symbolSwap);
    }
    if (textValues !== undefined) {
      if (definitionId)
        throw new Error("配置ごとの文言は画面の Symbol 配置にだけ入れられます");
      applyTextValues(next, object, textValues);
    }
    // 外すのは表示元を付ける前、付けるのは表示元を外した後（下）に当てる。
    if (textArgument === null) detachTextArgument(object);
    if (equipmentProperty !== undefined) {
      if (object.shape.type !== "text" || !definitionId)
        throw new Error("機器情報は共有定義内のTextだけに設定できます");
      if (equipmentProperty !== null) assertFixedText(object);
      if (equipmentProperty === null) delete object.shape.equipmentProperty;
      else object.shape.equipmentProperty = { ...equipmentProperty };
    }
    if (slotBinding !== undefined) {
      if (
        (object.shape.type !== "text" && object.shape.type !== "level") ||
        !definitionId
      )
        throw new Error("slot表示は共有定義内のTextと液位だけに設定できます");
      if (slotBinding !== null) assertFixedText(object);
      if (slotBinding === null) delete object.shape.slotBinding;
      else object.shape.slotBinding = slotBinding;
    }
    if (press !== undefined) {
      if (object.shape.type !== "text" || !definitionId)
        throw new Error("押すと書く指定は共有定義内のTextだけに設定できます");
      if (press === null) delete object.shape.press;
      else object.shape.press = press;
    }
    if (stateColor !== undefined) {
      if (!(isAreaShape(object.shape) || object.shape.type === "polyline"))
        throw new Error("状態色の追従は矩形・楕円・線だけに設定できます");
      if (stateColor === null) delete object.shape.stateColor;
      else object.shape.stateColor = structuredClone(stateColor);
    }
    if (tagColor !== undefined) {
      if (
        definitionId ||
        !(isAreaShape(object.shape) || object.shape.type === "polyline")
      )
        throw new Error(
          "タグの色は画面の矩形・楕円・多角形・線だけに設定できます",
        );
      if (tagColor === null) {
        delete object.shape.binding;
        delete object.shape.boolColor;
      } else {
        object.shape.binding = structuredClone(tagColor.binding);
        object.shape.boolColor = structuredClone(tagColor.boolColor);
      }
    }
    if (label !== undefined) {
      if (!isAreaShape(object.shape))
        throw new Error("図形の文字は矩形・楕円・多角形にだけ設定できます");
      // 同じ値なら finish の比較で no-op になる。
      if (label === null) delete object.shape.label;
      else {
        const argument = object.shape.label?.textArgument;
        const parsed = parseShapeLabel(label);
        // 「文字」のフォームは宣言への参照を持たないので、書式や文言を替えても残す（#345）。
        if (argument) {
          if (parsed.binding) assertFixedText(object);
          parsed.textArgument = argument;
        }
        object.shape.label = parsed;
        registerStateTranslations(
          next,
          object.shape.label.stateDisplay ?? object.shape.label.boolDisplay,
        );
      }
    }
    if (
      translatedLabel !== undefined &&
      isAreaShape(object.shape) &&
      object.shape.label
    ) {
      const map = projectTranslation(
        next,
        normalizeTextNewlines(translatedLabel),
      );
      if (map) object.shape.label.textTranslations = map;
      else delete object.shape.label.textTranslations;
    }
    if (translatedText !== undefined && object.shape.type === "text") {
      const map = projectTranslation(
        next,
        normalizeTextNewlines(translatedText),
      );
      if (map) object.shape.textTranslations = map;
      else delete object.shape.textTranslations;
    }
    if (stateColors !== undefined) {
      if (object.shape.type !== "text" || !definitionId)
        throw new Error(
          "状態の色に従う指定は共有定義内のTextだけに設定できます",
        );
      if (stateColors === null) delete object.shape.stateColors;
      else object.shape.stateColors = structuredClone(stateColors);
    }
    if (binding === null && alarmColor)
      throw new Error("タグの割り当ての解除と警報の色の設定は同時に行えません");
    if (binding !== undefined) {
      if (
        definitionId ||
        (object.shape.type !== "text" && object.shape.type !== "level")
      )
        throw new Error("タグは画面の Text か液位に割り当ててください");
      if (binding === null) delete object.shape.binding;
      else object.shape.binding = binding;
    }
    if (textArgument)
      attachTextArgument(
        next.symbols.find((item) => item.id === definitionId),
        object,
        textArgument,
      );
    if (level !== undefined) {
      if (object.shape.type !== "level")
        throw new Error("下限・上限・向きは液位にだけ設定できます");
      const next = {
        ...object.shape,
        direction: level.direction,
        min: level.min,
        max: level.max,
      };
      if (level.direction !== "up" && level.direction !== "right")
        throw new Error("液位の向きを選択してください");
      validateLevelShape(next);
      if (level.background === undefined) delete next.background;
      else next.background = level.background;
      object.shape = next;
    }
    if (clock !== undefined) {
      if (object.shape.type !== "clock")
        throw new Error("日時の書式は時計にだけ設定できます");
      const next = { type: "clock" as const, ...structuredClone(clock) };
      if (next.seconds !== true) delete next.seconds;
      validateClockShape(next);
      object.shape = next;
    }
    if (switchShape !== undefined) {
      if (object.shape.type !== "switch" || !definitionId)
        throw new Error(
          "切替スイッチの設定は共有定義内の切替スイッチだけに付けられます",
        );
      object.shape = { type: "switch", ...structuredClone(switchShape) };
    }
    if (table !== undefined) {
      if (object.shape.type !== "table")
        throw new Error("行・列・セルは表にだけ設定できます");
      for (const row of table.cells)
        for (const cell of row)
          registerStateTranslations(next, cell.boolDisplay);
      const nextTable = { type: "table" as const, ...structuredClone(table) };
      validateTableShape(nextTable, Boolean(definitionId));
      if (nextTable.border === undefined) delete nextTable.border;
      if (nextTable.background === undefined) delete nextTable.background;
      object.shape = nextTable;
    }
    if (alarmBadge !== undefined) {
      if (definitionId || object.shape.type !== "alarmBadge")
        throw new Error("警報・文字は警報の小札にだけ設定できます");
      const shape = {
        type: "alarmBadge" as const,
        ...structuredClone(alarmBadge),
      };
      if (shape.limit === undefined) delete shape.limit;
      validateAlarmBadgeTarget(shape, next.alarms?.definitions ?? []);
      object.shape = shape;
    }
    if (alarmBanner !== undefined) {
      if (definitionId || object.shape.type !== "alarmBanner")
        throw new Error("文字の書式は警報の帯にだけ設定できます");
      object.shape = {
        type: "alarmBanner" as const,
        style: {
          fontSize: alarmBanner.style.fontSize,
          fontWeight: alarmBanner.style.fontWeight,
        },
      };
    }
    if (
      eventList !== undefined ||
      eventListSource !== undefined ||
      eventListColumns !== undefined ||
      eventListAck !== undefined ||
      eventListTable !== undefined
    ) {
      if (definitionId || object.shape.type !== "eventList")
        throw new Error(
          "出すもの・出す表・見出し・列・ACK は警報の一覧にだけ設定できます",
        );
      if (eventListSource && eventListSource !== object.shape.source) {
        const { type, title, style } = object.shape;
        const table = eventListTableId(object.shape);
        object.shape = {
          type,
          ...eventListContent(eventListSource),
          ...(table && eventListSource !== "operationHistory" ? { table } : {}),
          ...(title ? { title } : {}),
          style,
        };
      }
      const shape = object.shape;
      // 列の名前が出すものに合うかは、保存の検査（schema）が確かめる。
      if (eventListColumns) shape.columns = [...eventListColumns] as never;
      if (eventListAck !== undefined) {
        if (shape.source !== "alarmCurrent")
          throw new Error("ACK は今出ている警報の一覧にだけ設定できます");
        if (eventListAck) shape.ack = true;
        else delete shape.ack;
      }
      if (eventListTable !== undefined) {
        if (shape.source === "operationHistory")
          throw new Error("出す表は警報の一覧にだけ設定できます");
        if (eventListTable) shape.table = eventListTable;
        else delete shape.table;
      }
      if (eventList) {
        shape.style = { fontSize: eventList.fontSize };
        const map = projectTranslation(next, eventList.translatedTitle);
        if (map && !eventList.title)
          throw new Error(
            "見出しの訳を付けるときは、見出しも入力してください。",
          );
        if (eventList.title)
          shape.title = {
            text: eventList.title,
            ...(map ? { textTranslations: map } : {}),
          };
        else delete shape.title;
      }
    }
    if (navButton !== undefined) {
      if (definitionId || object.shape.type !== "navButton")
        throw new Error("行き先・文字・色は画面切替ボタンにだけ設定できます");
      const shape = {
        type: "navButton" as const,
        ...structuredClone(navButton),
      };
      validateNavButtonShape(shape, next);
      for (const key of ["target", "currentFill", "currentTextColor"] as const)
        if (shape[key] === undefined) delete shape[key];
      object.shape = shape;
    }
    if (pageList !== undefined || pageListScreens !== undefined) {
      if (definitionId || object.shape.type !== "pageList")
        throw new Error("並べる画面・列・色は画面の一覧にだけ設定できます");
      const shape = {
        ...(pageList
          ? { type: "pageList" as const, ...structuredClone(pageList) }
          : object.shape),
        screenIds: [...(pageListScreens ?? object.shape.screenIds)],
      };
      validatePageListShape(shape, next);
      for (const key of ["currentFill", "currentTextColor"] as const)
        if (shape[key] === undefined) delete shape[key];
      object.shape = shape;
    }
    if (format !== undefined) {
      if (object.shape.type !== "text")
        throw new Error("数値の書式はTextにだけ設定できます");
      if (format === null) delete object.shape.format;
      else object.shape.format = { ...format };
    }
    if (boolDisplay !== undefined) {
      if (object.shape.type !== "text" || definitionId)
        throw new Error("bool の表示は画面直下のTextにだけ設定できます");
      if (boolDisplay === null) delete object.shape.boolDisplay;
      else {
        registerStateTranslations(next, boolDisplay);
        object.shape.boolDisplay = structuredClone(boolDisplay);
        // 真偽と状態の表示は 1 つの選択（#598 D5）。真偽を選ぶと状態の表は外れる。
        delete object.shape.stateDisplay;
      }
    }
    if (stateDisplay !== undefined) {
      if (object.shape.type !== "text" || definitionId)
        throw new Error("状態の表示は画面直下のTextにだけ設定できます");
      if (stateDisplay === null) delete object.shape.stateDisplay;
      else {
        if (!object.shape.binding)
          throw new Error("状態の表示はタグを表示するTextだけに設定できます");
        object.shape.stateDisplay = structuredClone(stateDisplay);
        registerStateTranslations(next, stateDisplay);
        // 真偽と状態の表示は 1 つの選択（#598 D5）。状態を選ぶと真偽は外れる。
        delete object.shape.boolDisplay;
      }
    }
    if (alarmColor !== undefined) {
      if (object.shape.type !== "text" || definitionId)
        throw new Error("警報の色は画面直下のTextにだけ設定できます");
      if (alarmColor === null) delete object.shape.alarmColor;
      else {
        if (object.shape.boolDisplay)
          throw new Error(
            "bool の表示を持つ Text には警報の色を設定できません。先に bool の表示を外してください。",
          );
        object.shape.alarmColor = { alarmId: alarmColor.alarmId };
      }
    }
    if (boolDisplay && object.shape.type === "text" && object.shape.alarmColor)
      throw new Error(
        "警報の色を持つ Text には bool の表示を設定できません。先に警報の色を外してください。",
      );
    // A Text that no longer reads a tag has no alarm color (same Undo as the unbind).
    if (
      object.shape.type === "text" &&
      object.shape.alarmColor &&
      !object.shape.binding
    ) {
      if (alarmColor)
        throw new Error("警報の色はタグを表示するTextだけに設定できます");
      delete object.shape.alarmColor;
    }
    // A Text that no longer reads a tag has no state to show (#598).
    if (
      object.shape.type === "text" &&
      object.shape.stateDisplay &&
      !object.shape.binding
    )
      delete object.shape.stateDisplay;
    if (
      object.shape.type === "text" &&
      object.shape.stateDisplay &&
      (object.shape.format || object.shape.alarmColor)
    )
      throw new Error(
        "状態の表示を持つ Text には数値の書式・警報の色を設定できません",
      );
    // A Text that no longer reads a tag has no bool to show.
    if (
      object.shape.type === "text" &&
      object.shape.boolDisplay &&
      !object.shape.binding
    ) {
      if (boolDisplay)
        throw new Error("bool の表示はタグを表示するTextだけに設定できます");
      delete object.shape.boolDisplay;
    }
    if (
      object.shape.type === "text" &&
      object.shape.boolDisplay &&
      object.shape.format
    )
      throw new Error("bool の表示と数値の書式は同時に設定できません");
    // A Text that no longer shows a value has no number to format.
    if (
      object.shape.type === "text" &&
      object.shape.format &&
      !object.shape.binding &&
      !object.shape.slotBinding
    ) {
      if (format)
        throw new Error(
          "数値の書式はタグかslotを表示するTextだけに設定できます",
        );
      delete object.shape.format;
    }
    if (textStyle !== undefined || fontSize !== undefined) {
      if (object.shape.type !== "text")
        throw new Error("文字書式はTextにだけ設定できます");
      if (textStyle !== undefined)
        object.shape.style = structuredClone(textStyle);
      if (fontSize !== undefined) object.shape.style.fontSize = fontSize;
    }
    if (text !== undefined) {
      if (object.shape.type !== "text")
        throw new Error("Text 以外に文字列は設定できません");
      if (typeof text !== "string")
        throw new Error("文字列を入力してください。");
      object.shape.text = normalizeTextNewlines(text);
    }
    if (
      points !== undefined ||
      strokeWidth !== undefined ||
      lineStyle !== undefined ||
      arrow !== undefined
    ) {
      if (object.shape.type !== "polyline")
        throw new Error("折れ線以外に頂点や線幅は設定できません");
      if (lineStyle !== undefined) setLineStyle(object.shape, lineStyle);
      if (points !== undefined) {
        const original = object.shape.points;
        for (const [i, j] of [
          [0, 0],
          [original.length - 1, points.length - 1],
        ])
          if (
            connectedVertex(object, i) &&
            (!points[j] ||
              points[j].x !== original[i].x ||
              points[j].y !== original[i].y)
          )
            throw new Error(
              "接続中の端点は直接変更できません。先に接続を解除してください。",
            );
        object.shape.points = points;
      }
      if (strokeWidth !== undefined) object.shape.strokeWidth = strokeWidth;
      if (arrow !== undefined) object.shape.arrow = parseLineArrow(arrow);
    }
  } else return unhandledCommand(command);
  return "finish";
}
