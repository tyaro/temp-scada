import type { SymbolUsage } from "./symbol-usages";
import type { Project, ProjectTranslations } from "./project";
export type SlotType = "bool" | "number" | "state";
/** Wire read type: a `state` slot reads its integer word as a number. */
export type SlotReadType = "bool" | "number";
export function slotReadType(type: SlotType): SlotReadType {
  return type === "bool" ? "bool" : "number";
}
/** Slot types whose equipment-type definition can give a display state. */
export function isStateSlotType(type: SlotType): boolean {
  return type === "bool" || type === "state";
}
/**
 * One state's text and color. `blink` (saved only when true) blinks the state
 * on the terminal's shared 1 s beat: `color` ⇄ `blinkColor` when given,
 * otherwise `color` ⇄ a faded `color` (#310, docs/design/graphics/bool-text-colors.md).
 */
export interface SlotStateLabel {
  text: string;
  textTranslations?: ProjectTranslations;
  color: string;
  blink?: true;
  /** The second color of a two-color blink; only together with `blink`. */
  blinkColor?: string;
}
/** Rows are evaluated top first; `bits` matches when that bit (0-31) is set. */
export interface SlotStateDisplay {
  source: "value" | "bits";
  rows: (SlotStateLabel & { match: number })[];
  otherwise: SlotStateLabel;
}
/** A Symbol definition declares only the role name and type. */
export interface SymbolReadSlot {
  name: string;
  type: SlotType;
  direction: "read";
}
/** State definitions live only on the equipment type. */
export interface EquipmentSlot extends SymbolReadSlot {
  /** Saved only as true: an unassigned slot then reads as "none", not as an error. */
  allowUnassigned?: true;
  /**
   * Default end of the tag name; the binding table joins it after a per-row
   * prefix. Opaque like a tag name: never trimmed, not blank, 512 chars at most.
   */
  tagSuffix?: string;
  boolDisplay?: { true: SlotStateLabel; false: SlotStateLabel };
  stateDisplay?: SlotStateDisplay;
  /** Present only on slots an operator may write; the slot is still read. */
  write?: SlotWrite;
  /** number slot only: the range and unit of the faceplate's bar (#311). */
  scale?: SlotScale;
  /** Display name (1-16 chars) used for the slot name on the faceplate (#311 F3). */
  label?: string;
  /** One line (1-64 chars) under the tuning window's item table. */
  description?: string;
  /** Where the faceplate shows the slot besides its rows (instrument-faceplate §2). */
  faceplate?: SlotFaceplate;
}
/**
 * `badge`・`text`: state slot. `alarm`・`lamp`: bool slot with a 1-6 char
 * `text`. `marker`・`hbar`: number slot with `scale`; a marker draws on the
 * bar of the slot `on`.
 */
export type SlotFaceplate =
  | { show: "badge" | "text" | "hbar" }
  | { show: "alarm" | "lamp"; text: string }
  | { show: "marker"; on: string };
export const MAX_FACEPLATE_LAMPS = 16;
/**
 * Display range of a number slot. `decimals` also limits the input digits and
 * is required for `write.input.step`. Independent of `write.input`.
 */
export interface SlotScale {
  min: number;
  max: number;
  /** 0-8 characters; saved only when not empty. */
  unit?: string;
  /** Integer 0-6. */
  decimals?: number;
}
/**
 * Operation of one slot. A button value is a boolean on a bool slot, a finite
 * number on a number slot and an integer 0-2147483647 on a state slot; `input`
 * is for number slots only. At least one of `buttons` and `input` is present.
 */
export interface SlotWrite {
  label: string;
  buttons?: { label: string; value: boolean | number }[];
  input?: { min: number; max: number; step?: number };
  /** When the slot may be written (instrument-faceplate §2, #311 F4a). */
  when?: SlotWriteWhen;
}
/**
 * The slot may be written only while another slot of the same type reads Good
 * with one of `values`: a state slot with 1-16 distinct integers
 * (0-2147483647), or a bool slot with exactly `[true]` or `[false]`.
 */
export interface SlotWriteWhen {
  slot: string;
  values: (number | boolean)[];
}
export const MAX_WRITE_WHEN_VALUES = 16;
export const WRITE_WHEN_SLOT_ERROR =
  "書ける条件の slot は、同じ種別の別の状態か bool の slot にしてください";
export const WRITE_WHEN_VALUES_ERROR =
  "書ける条件の値が条件の slot の型と合いません（状態は重ならない整数、bool は true か false の 1 つ）";
export interface EquipmentType {
  nameTranslations?: ProjectTranslations;
  id: string;
  name: string;
  slots: EquipmentSlot[];
}
export interface EquipmentBinding {
  slotName: string;
  externalName: string | null;
}
export interface EquipmentInstance {
  nameTranslations?: ProjectTranslations;
  id: string;
  typeId: string;
  code: string;
  name: string;
  bindings: EquipmentBinding[];
}
/** Checks what the schema cannot; the Rust `validate_slot_write` matches it. */
function validateSlotWrite(write: SlotWrite | undefined) {
  if (write?.input && write.input.min > write.input.max)
    throw new Error("操作の入力の下限が上限より大きいです");
  const values = write?.buttons?.map((button) => button.value) ?? [];
  if (new Set(values).size !== values.length)
    throw new Error("操作のボタンの値が重複しています");
}
/** 2^53: scaled values stay under it so the integer arithmetic is exact. */
const MAX_SAFE = 9007199254740992;

/**
 * Fraction digits of the shortest round-trip decimal form (`String(n)`),
 * expanding an exponent: `1e-7` has 7, `1.5e3` has 0. Rust's `{}` for f64
 * gives the same digits.
 */
export function fractionDigits(value: number): number {
  const [mantissa, exponent] = String(value).split("e");
  const own = mantissa.split(".")[1]?.length ?? 0;
  return Math.max(0, own - Number(exponent ?? 0));
}

const exceedsSafe = (value: number, decimals: number) =>
  Math.abs(value * 10 ** decimals) > MAX_SAFE;

/** Checks `scale` and `write.input.step`; the Rust `validate_slot_scale` matches it. */
export function validateSlotScale(slot: EquipmentSlot) {
  const decimals = slot.scale?.decimals;
  if (slot.scale) {
    const { min, max } = slot.scale;
    if (!(min < max)) throw new Error("表示の範囲の下限が上限以上です");
    if (
      decimals !== undefined &&
      (exceedsSafe(min, decimals) || exceedsSafe(max, decimals))
    )
      throw new Error("表示の範囲が小数桁に対して大きすぎます");
  }
  const input = slot.write?.input;
  const step = input?.step;
  if (step !== undefined && decimals === undefined)
    throw new Error(
      "増減の刻みは表示の範囲の小数桁がある slot だけに付けられます",
    );
  if (!input || decimals === undefined) return;
  if (step !== undefined && !(step > 0))
    throw new Error("増減の刻みは正の数にしてください");
  for (const [name, value] of [
    ["下限", input.min],
    ["上限", input.max],
    ["刻み", step],
  ] as const) {
    if (value === undefined) continue;
    if (fractionDigits(value) > decimals)
      throw new Error(`操作の入力の${name}が小数桁を超えています`);
    if (exceedsSafe(value, decimals))
      throw new Error(`操作の入力の${name}が小数桁に対して大きすぎます`);
  }
  // Compare in units of 10^-decimals: 0.3 - 0.1 in floats is below 0.2.
  if (step !== undefined) {
    const units = (value: number) => Math.round(value * 10 ** decimals);
    if (units(step) > units(input.max) - units(input.min))
      throw new Error("増減の刻みが操作の入力の範囲より大きいです");
  }
}

/** Cross-slot rules the schema cannot see; the Rust `validate_slot_faceplates` matches it. */
export function validateSlotFaceplates(slots: readonly EquipmentSlot[]) {
  let badges = 0,
    texts = 0,
    lamps = 0;
  for (const slot of slots) {
    const faceplate = slot.faceplate;
    if (faceplate?.show === "badge") badges++;
    else if (faceplate?.show === "text") texts++;
    else if (faceplate?.show === "alarm" || faceplate?.show === "lamp") lamps++;
    else if (faceplate?.show === "marker") {
      const target = slots.find((other) => other.name === faceplate.on);
      if (
        faceplate.on === slot.name ||
        target?.type !== "number" ||
        !target.scale ||
        // The bar is drawn only for a slot that is not itself a marker or an
        // hbar: a marker on one would never be drawn.
        target.faceplate?.show === "marker" ||
        target.faceplate?.show === "hbar"
      )
        throw new Error(
          "印を描く棒は、同じ種別の表示の範囲を持つ別の数値の slot（印・横の棒でないもの）にしてください",
        );
    }
  }
  if (badges > 1) throw new Error("状態の札は機器種別に 1 つまでです");
  if (texts > 1) throw new Error("制御の形式の文字は機器種別に 1 つまでです");
  if (lamps > MAX_FACEPLATE_LAMPS)
    throw new Error("警報とモードの灯は合わせて 16 個までです");
}

/**
 * The `write.when` pairs the schema cannot see (instrument-faceplate §2); the
 * Rust `validate_slot_write_conditions` matches it. A slot that names itself
 * is refused: its own value cannot gate its own write.
 */
export function validateSlotWriteConditions(slots: readonly EquipmentSlot[]) {
  for (const slot of slots) {
    const when = slot.write?.when;
    if (!when) continue;
    const target = slots.find((other) => other.name === when.slot);
    if (
      !target ||
      when.slot === slot.name ||
      (target.type !== "state" && target.type !== "bool")
    )
      throw new Error(WRITE_WHEN_SLOT_ERROR);
    const fits =
      target.type === "state"
        ? when.values.every(
            (value) => typeof value === "number" && Number.isInteger(value),
          ) && new Set(when.values).size === when.values.length
        : when.values.length === 1 && typeof when.values[0] === "boolean";
    if (!fits) throw new Error(WRITE_WHEN_VALUES_ERROR);
  }
}

/** Schema validates structure; this checks identity and references without adding defaults. */
export function validateEquipment(project: Project, ids: Set<string>) {
  const types = new Map<string, EquipmentType>();
  for (const type of project.equipmentTypes ?? []) {
    if (ids.has(type.id)) throw new Error("ID が重複しています");
    ids.add(type.id);
    types.set(type.id, type);
    const names = new Set<string>();
    for (const slot of type.slots) {
      if (names.has(slot.name)) throw new Error("slot名が重複しています");
      names.add(slot.name);
      const matches = new Set(slot.stateDisplay?.rows.map((row) => row.match));
      if (matches.size !== (slot.stateDisplay?.rows.length ?? 0))
        throw new Error("状態の行の値（ビット）が重複しています");
      validateSlotWrite(slot.write);
      validateSlotScale(slot);
    }
    validateSlotFaceplates(type.slots);
    validateSlotWriteConditions(type.slots);
  }
  const equipmentIds = new Set(project.equipment?.map((item) => item.id));
  for (const owner of [...project.screens, ...project.symbols])
    for (const object of owner.objects) {
      if (
        object.shape.type !== "symbol" ||
        object.shape.equipmentId === undefined
      )
        continue;
      if (!project.screens.includes(owner as Project["screens"][number]))
        throw new Error("共有定義に機器を関連付けできません");
      if (!equipmentIds.has(object.shape.equipmentId))
        throw new Error("関連付けた機器が見つかりません");
    }
  const codes = new Set<string>();
  for (const equipment of project.equipment ?? []) {
    if (ids.has(equipment.id)) throw new Error("ID が重複しています");
    ids.add(equipment.id);
    if (codes.has(equipment.code)) throw new Error("機器番号が重複しています");
    codes.add(equipment.code);
    const type = types.get(equipment.typeId);
    if (!type) throw new Error("機器種別が見つかりません");
    const slots = new Set(type.slots.map((slot) => slot.name)),
      bound = new Set<string>();
    for (const binding of equipment.bindings) {
      if (!slots.has(binding.slotName)) throw new Error("未宣言のslotです");
      if (bound.has(binding.slotName))
        throw new Error("slot割付が重複しています");
      bound.add(binding.slotName);
    }
  }
  validateTableEquipmentSlots(project, types);
}

/**
 * 画面直下の表のセルの `equipmentSlot`（#312 W3a）: 機器が台帳にあり、その種別に
 * slot があること。状態の色は bool・state の slot だけ。Rust の
 * `validate_table_equipment_slots` と同じ順と文言。
 */
function validateTableEquipmentSlots(
  project: Project,
  types: ReadonlyMap<string, EquipmentType>,
) {
  for (const screen of project.screens)
    for (const object of screen.objects) {
      if (object.shape.type !== "table") continue;
      for (const cell of object.shape.cells.flat()) {
        const target = cell.equipmentSlot;
        if (!target) continue;
        const equipment = project.equipment?.find(
          (item) => item.id === target.equipmentId,
        );
        if (!equipment) throw new Error("表のセルの機器が見つかりません");
        const slot = types
          .get(equipment.typeId)
          ?.slots.find((item) => item.name === target.slotName);
        if (!slot) throw new Error("表のセルの機器の種別にslotがありません");
        if (cell.stateColors && !isStateSlotType(slot.type))
          throw new Error("状態の色に従う指定にはboolかstateのslotが必要です");
      }
    }
}

export interface EquipmentUsage extends Omit<SymbolUsage, "symbolId"> {
  equipmentId: string;
  /** Symbol 配置の定義。画面直下の表（セルの `equipmentSlot`、#312 W3a）は無し。 */
  symbolId?: string;
}
/** 画面直下の表のセルがこの機器の slot を指すか（#312 W3a）。 */
export function tableUsesEquipment(
  shape: Project["screens"][number]["objects"][number]["shape"],
  equipmentId: string,
): boolean {
  return (
    shape.type === "table" &&
    shape.cells.some((row) =>
      row.some((cell) => cell.equipmentSlot?.equipmentId === equipmentId),
    )
  );
}
/** Derived index: hidden and locked placements in every screen remain usages. */
export function equipmentUsages(
  project: Project,
  equipmentId: string,
): EquipmentUsage[] {
  return project.screens.flatMap((screen) =>
    [...screen.objects]
      .sort((a, b) => a.order - b.order)
      .flatMap((object) =>
        (object.shape.type === "symbol" &&
          object.shape.equipmentId === equipmentId) ||
        tableUsesEquipment(object.shape, equipmentId)
          ? [
              {
                equipmentId,
                ...(object.shape.type === "symbol"
                  ? { symbolId: object.shape.symbolId }
                  : {}),
                screenId: screen.id,
                screenName: screen.name,
                objectId: object.id,
                order: object.order,
                x: object.x,
                y: object.y,
                ...(object.name ? { name: object.name } : {}),
                ...(object.visible === false ? { visible: false } : {}),
              },
            ]
          : [],
      ),
  );
}
