import {
  projectTranslation,
  registerStateTranslations,
} from "../screen-localization";
import { equipmentUsages } from "../equipment";
import { applyBindingTableChanges } from "../equipment-binding-table";
import type { Project } from "../project";
import type { EquipmentType, EquipmentInstance } from "../equipment";
import type { EquipmentCommand } from "./commands";
import { newId } from "./model-helpers";
import { unhandledCommand } from "./unhandled-command";
/** Candidate only. Shared finish validates references and records one atomic edit. */
export function applyEquipmentCommand(
  next: Project,
  command: EquipmentCommand,
) {
  const typeById = (id: string): EquipmentType => {
    const found = next.equipmentTypes?.find((type) => type.id === id);
    if (!found) throw new Error("機器種別が見つかりません");
    return found;
  };
  const byId = (id: string): EquipmentInstance => {
    const found = next.equipment?.find((item) => item.id === id);
    if (!found) throw new Error("機器が見つかりません");
    return found;
  };
  if (
    command.type === "create-equipment-type" ||
    command.type === "update-equipment-type"
  )
    for (const slot of command.slots)
      registerStateTranslations(next, slot.stateDisplay ?? slot.boolDisplay);
  switch (command.type) {
    case "create-equipment-type": {
      const names = projectTranslation(next, command.translatedName ?? "");
      (next.equipmentTypes ??= []).push({
        id: newId(),
        name: command.name.trim(),
        ...(names ? { nameTranslations: names } : {}),
        slots: structuredClone(command.slots),
      });
      return;
    }
    case "update-equipment-type": {
      const type = typeById(command.typeId);
      for (const item of next.equipment ?? []) {
        if (item.typeId !== type.id) continue;
        for (const binding of item.bindings) {
          const old = type.slots.find(
            (slot) => slot.name === binding.slotName,
          )!;
          const replacement = command.slots.find(
            (slot) => slot.name === binding.slotName,
          );
          if (
            !replacement ||
            replacement.type !== old.type ||
            replacement.direction !== old.direction
          )
            throw new Error("採用中slotの削除・改名・型変更はできません");
        }
      }
      type.name = command.name.trim();
      if (command.translatedName !== undefined) {
        const names = projectTranslation(next, command.translatedName);
        if (names) type.nameTranslations = names;
        else delete type.nameTranslations;
      }
      type.slots = structuredClone(command.slots);
      return;
    }
    case "remove-equipment-type":
      typeById(command.typeId);
      if (next.equipment?.some((item) => item.typeId === command.typeId))
        throw new Error("使用中の機器種別です");
      next.equipmentTypes = next.equipmentTypes!.filter(
        (type) => type.id !== command.typeId,
      );
      return;
    case "create-equipment": {
      const names = projectTranslation(next, command.translatedName ?? "");
      typeById(command.typeId);
      (next.equipment ??= []).push({
        id: newId(),
        typeId: command.typeId,
        ...(names ? { nameTranslations: names } : {}),
        code: command.code.trim(),
        name: command.name.trim(),
        bindings: command.bindings.map((binding) => ({ ...binding })),
      });
      return;
    }
    case "update-equipment": {
      const item = byId(command.equipmentId);
      item.code = command.code.trim();
      item.name = command.name.trim();
      if (command.translatedName !== undefined) {
        const names = projectTranslation(next, command.translatedName);
        if (names) item.nameTranslations = names;
        else delete item.nameTranslations;
      }
      item.bindings = command.bindings.map((binding) => ({ ...binding }));
      return;
    }
    case "remove-equipment":
      byId(command.equipmentId);
      if (equipmentUsages(next, command.equipmentId).length)
        throw new Error("図面で使用中の機器は削除できません");
      for (const { name, template } of next.screens)
        if (
          template?.sharedEquipment?.includes(command.equipmentId) ||
          template?.instances.some((row) =>
            Object.entries(row.equipment ?? {})
              .flat()
              .includes(command.equipmentId),
          )
        )
          throw new Error(
            `ひな形「${name}」の表で使用中の機器は削除できません`,
          );
      next.equipment = next.equipment!.filter(
        (item) => item.id !== command.equipmentId,
      );
      return;
    case "assign-equipment-tags":
      applyBindingTableChanges(next, command.changes);
      return;
    default:
      return unhandledCommand(command);
  }
}
