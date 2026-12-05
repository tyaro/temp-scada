import { slotPresentation, type SlotPresentation } from "./slot-presentation";
export {
  slotPresentation,
  type SlotPresentation,
  type SlotStatus,
} from "./slot-presentation";
import type { Project, SymbolDefinition } from "./project";
import { shapeSlotNames } from "./shape-bindings";
import {
  isStateSlotType,
  slotReadType,
  type EquipmentSlot,
  type SlotReadType,
  type SlotType,
} from "./equipment";

/** Shared declarations describe roles, never equipment-specific tag names. */
export function validateSymbolSlots(project: Project) {
  for (const owner of [...project.screens, ...project.symbols]) {
    const definition = project.symbols.includes(owner as SymbolDefinition)
      ? (owner as SymbolDefinition)
      : undefined;
    const slots = new Set<string>();
    for (const slot of definition?.readSlots ?? []) {
      if (slots.has(slot.name))
        throw new Error("Symbolの読取slot名が重複しています");
      slots.add(slot.name);
    }
    for (const object of owner.objects) {
      if (object.shape.type === "level" && object.shape.slotBinding) {
        const slotName = object.shape.slotBinding.slotName;
        if (!definition)
          throw new Error("slot表示は共有定義内だけに設定できます");
        if (
          !definition.readSlots?.some(
            (slot) => slot.name === slotName && slot.type === "number",
          )
        )
          throw new Error("液位にはnumberのslotが必要です");
        continue;
      }
      if (object.shape.type === "switch") {
        // #312 W2a: Rust の `Project::from_json` と同じ順と文言。
        if (!definition)
          throw new Error("切替スイッチは共有定義の中だけに置けます");
        const slotName = object.shape.slotBinding.slotName;
        const slot = definition.readSlots?.find(
          (slot) => slot.name === slotName,
        );
        if (slot && !isStateSlotType(slot.type))
          throw new Error("切替スイッチにはboolかstateのslotが必要です");
        if (!slot) throw new Error("Symbolの読取slot宣言が見つかりません");
        continue;
      }
      if (object.shape.type === "table") {
        for (const cell of object.shape.cells.flat()) {
          if (cell.equipmentSlot && definition)
            throw new Error(
              "表のセルの機器のslotは画面直下の表だけに設定できます",
            );
          if (!cell.slotBinding) continue;
          if (!definition)
            throw new Error("表のセルのslotは共有定義内の表だけに設定できます");
          const slotName = cell.slotBinding.slotName;
          const slot = definition.readSlots?.find(
            (slot) => slot.name === slotName,
          );
          if (!slot) throw new Error("Symbolの読取slot宣言が見つかりません");
          if (cell.stateColors && !isStateSlotType(slot.type))
            throw new Error(
              "状態の色に従う指定にはboolかstateのslotが必要です",
            );
        }
        continue;
      }
      if (object.shape.type !== "text") continue;
      if (object.shape.press !== undefined && !object.shape.slotBinding)
        throw new Error("押すと書く指定はslotのあるTextだけに付けられます");
      if (object.shape.equipmentProperty && !definition)
        throw new Error("機器情報は共有定義内のTextだけに設定できます");
      if (!object.shape.slotBinding) continue;
      if (!definition)
        throw new Error("slot表示は共有定義内のTextだけに設定できます");
      const slotName = object.shape.slotBinding.slotName;
      if (
        object.shape.stateColors &&
        !definition.readSlots?.some(
          (slot) => slot.name === slotName && isStateSlotType(slot.type),
        )
      )
        throw new Error("状態の色に従う指定にはboolかstateのslotが必要です");
      if (!slots.has(object.shape.slotBinding.slotName))
        throw new Error("Symbolの読取slot宣言が見つかりません");
    }
  }
}

export type EquipmentContext = Pick<Project, "equipmentTypes" | "equipment"> & {
  readSlot?: (
    equipmentId: string,
    slotName: string,
    expectedType: SlotReadType,
    externalName: string,
  ) => SlotPresentation;
};
/** Saved context takes priority over accepted runtime results, one Text at a time. */
export function resolveSymbolSlot(
  definition: SymbolDefinition,
  slotName: string,
  equipmentId?: string,
  context?: EquipmentContext,
): SlotPresentation {
  const requirement = definition.readSlots?.find(
    (slot) => slot.name === slotName,
  );
  // Invalid definitions are normally rejected by parseProject; keep this renderer fail closed.
  if (!requirement) return slotPresentation("missingSlot");
  return resolveEquipmentSlot(equipmentId, slotName, requirement.type, context);
}

/** Shared saved-context checks for Symbol roles and equipment read details. */
export function resolveEquipmentSlot(
  equipmentId: string | undefined,
  slotName: string,
  expectedType: SlotType,
  context?: EquipmentContext,
): SlotPresentation {
  const equipment = context?.equipment?.find((item) => item.id === equipmentId);
  if (!equipment) return slotPresentation("unbound");
  const type = context?.equipmentTypes?.find(
    (item) => item.id === equipment.typeId,
  );
  const slot = type?.slots.find((item) => item.name === slotName);
  if (!slot) return slotPresentation("missingSlot");
  if (slot.type !== expectedType) return slotPresentation("typeMismatch");
  const binding = equipment.bindings.find((item) => item.slotName === slotName);
  if (!binding) return slotPresentation("unadopted");
  if (binding.externalName === null) return slotPresentation("unassigned");
  return (
    context?.readSlot?.(
      equipment.id,
      slotName,
      slotReadType(expectedType),
      binding.externalName,
    ) ?? slotPresentation("disconnected")
  );
}

/**
 * 画面直下の表の `equipmentSlot` のセル（#312 W3a）の読取と slot の定義。
 * 宣言の型は無いので、機器の種別の slot の型で読む（保存時の検査で機器と slot の
 * 存在は保証されるが、描画は fail closed にする）。
 */
export function resolveTableEquipmentSlot(
  equipmentId: string | undefined,
  slotName: string,
  context?: EquipmentContext,
): { display: SlotPresentation; slot?: EquipmentSlot; code?: string } {
  const equipment = context?.equipment?.find((item) => item.id === equipmentId);
  if (!equipment) return { display: slotPresentation("unbound") };
  const slot = context?.equipmentTypes
    ?.find((item) => item.id === equipment.typeId)
    ?.slots.find((item) => item.name === slotName);
  if (!slot)
    return { display: slotPresentation("missingSlot"), code: equipment.code };
  return {
    display: resolveEquipmentSlot(equipment.id, slotName, slot.type, context),
    slot,
    code: equipment.code,
  };
}

/**
 * The equipment-type slot behind a Symbol role, only when it exists with the
 * declared type; the reading itself is resolved by `resolveSymbolSlot`.
 */
export function symbolEquipmentSlot(
  definition: SymbolDefinition,
  slotName: string,
  equipmentId?: string,
  context?: EquipmentContext,
): EquipmentSlot | undefined {
  const requirement = definition.readSlots?.find(
    (slot) => slot.name === slotName,
  );
  const equipment = context?.equipment?.find((item) => item.id === equipmentId);
  const slot = context?.equipmentTypes
    ?.find((item) => item.id === equipment?.typeId)
    ?.slots.find((item) => item.name === slotName);
  return requirement && slot?.type === requirement.type ? slot : undefined;
}

/** All children remain references, including hidden and locked Text. */
export function symbolSlotUsages(
  definition: SymbolDefinition,
  slotName: string,
) {
  return definition.objects.filter((object) =>
    shapeSlotNames(object.shape).includes(slotName),
  );
}
