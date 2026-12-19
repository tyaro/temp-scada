import type { Project } from "../../project";
import type { EquipmentCommand } from "../../editor/commands";
import type { EquipmentSlot } from "../../equipment";
import { slotDisplayError } from "../../slot-display-edit";
import {
  slotFaceplateError,
  slotScaleError,
  slotWriteError,
  slotsFaceplateError,
  slotsWriteWhenError,
} from "../../slot-write-edit";
import { tagSuffixProblem } from "../../equipment-binding-table";
export function equipmentTypeFormCommand(
  input: {
    connected: boolean;
    targetKey?: string;
    typeId?: string;
    data: Pick<FormData, "get">;
  },
  project: Project,
  generation: number,
): EquipmentCommand {
  const typeId = input.typeId ?? "";
  if (
    !input.connected ||
    input.targetKey !==
      `${generation}:${project.manifest.projectId}:${typeId || "new"}`
  )
    throw new Error("機器種別の編集対象が変わりました");
  if (typeId && !project.equipmentTypes?.some((type) => type.id === typeId))
    throw new Error("機器種別が見つかりません");
  const data = input.data;
  let value: unknown;
  try {
    value = JSON.parse(String(data.get("slots") ?? ""));
  } catch {
    throw new Error("読取slotの入力が不正です");
  }
  if (!Array.isArray(value) || value.length > 64)
    throw new Error("読取slotは64件以下にしてください");
  const slots: EquipmentSlot[] = value.map((row: unknown) => {
    if (
      !row ||
      typeof row !== "object" ||
      !("name" in row) ||
      typeof row.name !== "string" ||
      !("type" in row) ||
      (row.type !== "bool" && row.type !== "number" && row.type !== "state") ||
      !("direction" in row) ||
      row.direction !== "read"
    )
      throw new Error("読取slotの名前と型を確認してください");
    // The remaining shape is checked by the schema when the edit is applied.
    const extra = row as Partial<EquipmentSlot>;
    if (
      extra.stateDisplay &&
      (typeof extra.stateDisplay !== "object" ||
        !Array.isArray(extra.stateDisplay.rows) ||
        !extra.stateDisplay.otherwise)
    )
      throw new Error("状態の定義の入力が不正です");
    if (extra.tagSuffix !== undefined && typeof extra.tagSuffix !== "string")
      throw new Error("タグ名の末尾の入力が不正です");
    if (
      extra.write !== undefined &&
      (!extra.write ||
        typeof extra.write !== "object" ||
        typeof extra.write.label !== "string" ||
        (extra.write.buttons !== undefined &&
          !Array.isArray(extra.write.buttons)) ||
        extra.write.buttons?.some(
          (button) =>
            !button ||
            typeof button !== "object" ||
            typeof button.label !== "string",
        ) ||
        (extra.write.input !== undefined &&
          (!extra.write.input || typeof extra.write.input !== "object")) ||
        (extra.write.when !== undefined &&
          (!extra.write.when ||
            typeof extra.write.when !== "object" ||
            typeof extra.write.when.slot !== "string" ||
            !Array.isArray(extra.write.when.values))))
    )
      throw new Error("操作の入力が不正です");
    if (
      extra.scale !== undefined &&
      (!extra.scale ||
        typeof extra.scale !== "object" ||
        typeof extra.scale.min !== "number" ||
        typeof extra.scale.max !== "number" ||
        (extra.scale.unit !== undefined &&
          typeof extra.scale.unit !== "string"))
    )
      throw new Error("表示の範囲の入力が不正です");
    if (
      (extra.label !== undefined && typeof extra.label !== "string") ||
      (extra.description !== undefined &&
        typeof extra.description !== "string") ||
      (extra.faceplate !== undefined &&
        (!extra.faceplate ||
          typeof extra.faceplate !== "object" ||
          typeof extra.faceplate.show !== "string"))
    )
      throw new Error("小窓の表示の入力が不正です");
    // An empty unit and an unset digit count are not saved.
    const scale = extra.scale && {
      min: extra.scale.min,
      max: extra.scale.max,
      ...(extra.scale.unit ? { unit: extra.scale.unit } : {}),
      ...(extra.scale.decimals !== undefined && extra.scale.decimals !== null
        ? { decimals: extra.scale.decimals }
        : {}),
    };
    return {
      name: row.name,
      type: row.type,
      direction: "read",
      ...(extra.allowUnassigned === true ? { allowUnassigned: true } : {}),
      // An empty field means no suffix; other text is kept as typed.
      ...(extra.tagSuffix ? { tagSuffix: extra.tagSuffix } : {}),
      ...(extra.boolDisplay ? { boolDisplay: extra.boolDisplay } : {}),
      ...(extra.stateDisplay ? { stateDisplay: extra.stateDisplay } : {}),
      ...(extra.write ? { write: extra.write } : {}),
      ...(scale ? { scale } : {}),
      // An empty display name or description is not saved.
      ...(extra.label ? { label: extra.label } : {}),
      ...(extra.description ? { description: extra.description } : {}),
      ...(extra.faceplate ? { faceplate: extra.faceplate } : {}),
    };
  });
  const seen = new Set<string>();
  for (const slot of slots) {
    if (
      !/^[A-Za-z_][A-Za-z0-9_]{0,63}$/.test(slot.name) ||
      /[^A-Za-z0-9_]/.test(slot.name)
    )
      throw new Error(
        "slot名は英字か_で始まる英数字と_の64文字以内にしてください",
      );
    if (seen.has(slot.name)) throw new Error("slot名が重複しています");
    seen.add(slot.name);
    const problem =
      tagSuffixProblem(slot.tagSuffix ?? "") ??
      slotDisplayError(slot) ??
      slotWriteError(slot) ??
      slotScaleError(slot) ??
      slotFaceplateError(slot);
    if (problem) throw new Error(problem);
  }
  const across = slotsFaceplateError(slots) ?? slotsWriteWhenError(slots);
  if (across) throw new Error(across);
  const name = String(data.get("name") ?? "");
  const translated = data.get("translatedName");
  const translation =
    typeof translated === "string" ? { translatedName: translated } : {};
  return typeId
    ? { type: "update-equipment-type", typeId, name, slots, ...translation }
    : { type: "create-equipment-type", name, slots, ...translation };
}
