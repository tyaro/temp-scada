import type { Project } from "../project";
import { symbolSlotUsages } from "../symbol-slots";
import { canvasColors } from "../canvas-colors";
import type { SymbolCommand } from "./commands";
import {
  centerObject,
  copySymbol,
  newId,
  screenName,
  symbolUsage,
} from "./model-helpers";
import {
  applyTextArgumentCommand,
  isTextArgumentCommand,
} from "./text-argument-handler";
import { unhandledCommand } from "./unhandled-command";

/** Mutates only the candidate. Validation and revision updates belong to applyCommand. */
export function applySymbolCommand(
  next: Project,
  command: SymbolCommand,
): void {
  if (command.type === "create-symbol") {
    next.symbols.push({
      id: newId(),
      name: screenName(command.name),
      width: command.width,
      height: command.height,
      objects: [
        {
          id: newId(),
          order: 0,
          rotation: 0,
          x: command.width * 0.2,
          y: command.height * 0.2,
          width: command.width * 0.6,
          height: command.height * 0.6,
          shape: {
            type: "rectangle",
            paint: {
              fill: {
                enabled: true,
                paint: { type: "solid", color: "#83bfcd", alpha: 1 },
              },
              stroke: null,
            },
          },
        },
      ],
      folders: [],
    });
    return;
  }
  const definition = next.symbols.find((s) => s.id === command.symbolId);
  if (!definition) throw new Error("Symbol 定義が見つかりません");
  if (isTextArgumentCommand(command))
    return applyTextArgumentCommand(next, definition, command);
  if (command.type === "add-symbol-slot") {
    if (definition.readSlots?.some((slot) => slot.name === command.name))
      throw new Error("読取slot名が重複しています");
    (definition.readSlots ??= []).push({
      name: command.name,
      type: command.slotType,
      direction: "read",
    });
    return;
  }
  if (
    command.type === "update-symbol-slot" ||
    command.type === "remove-symbol-slot"
  ) {
    const slot = definition.readSlots?.find(
      (slot) => slot.name === command.slotName,
    );
    if (!slot) throw new Error("読取slot宣言が見つかりません");
    const changed =
      command.type === "remove-symbol-slot" ||
      slot.name !== command.name ||
      slot.type !== command.slotType;
    if (changed && symbolSlotUsages(definition, slot.name).length)
      throw new Error(
        "Textや表で使用中の読取slotは改名・型変更・削除できません。先にTextや表のセルの割付を解除してください。",
      );
    if (command.type === "remove-symbol-slot") {
      definition.readSlots = definition.readSlots!.filter(
        (item) => item.name !== slot.name,
      );
      if (!definition.readSlots.length) delete definition.readSlots;
    } else {
      if (
        definition.readSlots!.some(
          (item) => item !== slot && item.name === command.name,
        )
      )
        throw new Error("読取slot名が重複しています");
      slot.name = command.name;
      slot.type = command.slotType;
    }
    return;
  }
  if (command.type === "add-symbol-readout") {
    const slot = definition.readSlots?.find(
      (item) => item.name === command.slotName,
    );
    if (command.requireExisting && !slot)
      throw new Error(
        "読取slot宣言が変更されました。現在の宣言から操作し直してください。",
      );
    if (slot && slot.type !== command.slotType)
      throw new Error("宣言済みslotの型と一致しません");
    if (!slot)
      (definition.readSlots ??= []).push({
        name: command.slotName,
        type: command.slotType,
        direction: "read",
      });
    definition.objects.push({
      id: newId(),
      order: Math.max(-1, ...definition.objects.map((o) => o.order)) + 1,
      x: 0,
      y: 0,
      rotation: 0,
      width: Math.min(240, definition.width),
      height: Math.min(40, definition.height),
      fill: canvasColors("#0b1220").newText,
      shape: {
        type: "text",
        text: command.slotName,
        style: { fontSize: 16, fontWeight: "normal", align: "left" },
        slotBinding: { slotName: command.slotName },
      },
    });
    return;
  }
  if (command.type === "update-symbol")
    Object.assign(definition, {
      name: screenName(command.name),
      width: command.width,
      height: command.height,
    });
  else if (command.type === "duplicate-symbol") {
    next.symbols.push(copySymbol(definition));
  } else if (command.type === "remove-symbol") {
    if (symbolUsage(next, definition.id))
      throw new Error("配置で使用中の Symbol 定義は削除できません");
    next.symbols = next.symbols.filter((s) => s.id !== definition.id);
  } else if (command.type === "place-symbol") {
    const target = next.screens.find((s) => s.id === command.screenId);
    if (!target) throw new Error("画面が見つかりません");
    target.objects.push({
      id: newId(),
      order: Math.max(-1, ...target.objects.map((o) => o.order)) + 1,
      rotation: 0,
      x: 40,
      y: 40,
      width: definition.width,
      height: definition.height,
      fill: canvasColors(target.background).newShape,
      shape: {
        type: "symbol",
        colorMode: "monochrome",
        symbolId: definition.id,
      },
    });
    centerObject(target.objects.at(-1)!, command.center);
  } else return unhandledCommand(command);
}
