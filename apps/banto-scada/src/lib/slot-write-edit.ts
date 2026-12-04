import {
  MAX_WRITE_WHEN_VALUES,
  validateSlotFaceplates,
  validateSlotScale,
  WRITE_WHEN_SLOT_ERROR,
  WRITE_WHEN_VALUES_ERROR,
  type EquipmentSlot,
  type SlotFaceplate,
  type SlotType,
  type SlotWrite,
} from "./equipment";

/** Editing helpers for the operation (`write`) of an equipment-type slot (O1b). */

export const WRITE_BUTTON_LIMIT = 4;
export const WRITE_LABEL_MAX = 40;
export const WRITE_BUTTON_LABEL_MAX = 12;
const STATE_MAX = 2147483647;
// Same rule as the schema's slotWriteLabel: no surrounding space, no control
// characters or line/paragraph separators. Built from codes to stay one line.
const EDGE_SPACE = new RegExp(
  "^[\\u0020\\u00a0\\u1680\\u2000-\\u200a\\u202f\\u205f\\u3000\\ufeff]|[\\u0020\\u00a0\\u1680\\u2000-\\u200a\\u202f\\u205f\\u3000\\ufeff]$",
);
const CONTROL = new RegExp("[\\u0000-\\u001f\\u007f-\\u009f\\u2028\\u2029]");
/** Half-width decimal only: optional "-", digits, optional fraction (§3). */
const DECIMAL = /^-?\d+(\.\d+)?$/;

/** A start that reads as an example and is valid as it is. */
export function defaultSlotWrite(type: SlotType): SlotWrite {
  if (type === "bool")
    return {
      label: "操作",
      buttons: [
        { label: "入", value: true },
        { label: "切", value: false },
      ],
    };
  if (type === "number") return { label: "設定", input: { min: 0, max: 100 } };
  return { label: "選択", buttons: [{ label: "0", value: 0 }] };
}

export const SCALE_UNIT_MAX = 8;
export const SCALE_DECIMALS_MAX = 6;

/** A start for the display range of a number slot (#311). */
export function defaultSlotScale(): NonNullable<EquipmentSlot["scale"]> {
  return { min: 0, max: 100 };
}

/** A typed number: the decimal it spells, or NaN while it is not one yet. */
export function parseWriteNumber(text: string): number {
  return DECIMAL.test(text) ? Number(text) : Number.NaN;
}

/** The next value a new button gets: the other bool, or one past the largest. */
export function nextButtonValue(
  type: SlotType,
  write: SlotWrite,
): boolean | number {
  const values = (write.buttons ?? []).map((button) => button.value);
  if (type === "bool") return !values.includes(true);
  const numbers = values.filter(
    (value): value is number => typeof value === "number" && isFinite(value),
  );
  const next = numbers.length ? Math.floor(Math.max(...numbers)) + 1 : 0;
  return type === "state" ? Math.min(Math.max(next, 0), STATE_MAX) : next;
}

export function writeLabelProblem(
  text: string,
  max: number,
  noun = "見出し",
): string | undefined {
  if (!text) return `${noun}を入れてください`;
  // The schema limit counts code points, not UTF-16 units.
  if ([...text].length > max) return `${noun}は${max}文字以内にしてください`;
  if (EDGE_SPACE.test(text)) return `${noun}の前後に空白は入れられません`;
  if (CONTROL.test(text)) return `${noun}に改行や制御文字は入れられません`;
  return undefined;
}

export function buttonValueProblem(
  type: SlotType,
  value: unknown,
): string | undefined {
  if (type === "bool")
    return typeof value === "boolean" ? undefined : "値は true か false です";
  if (typeof value !== "number" || !isFinite(value))
    return type === "state"
      ? "値は整数で入れてください"
      : "値は半角の数で入れてください";
  if (
    type === "state" &&
    (!Number.isInteger(value) || value < 0 || value > STATE_MAX)
  )
    return `値は0〜${STATE_MAX}の整数です`;
  return undefined;
}

/** The first problem of a slot's operation, without the slot name. */
export function slotWriteProblem(
  type: SlotType,
  write: SlotWrite,
): string | undefined {
  const label = writeLabelProblem(write.label, WRITE_LABEL_MAX);
  if (label) return label;
  const buttons = write.buttons ?? [];
  if (!write.input && !buttons.length)
    return "ボタンか数値の入力を1つ以上置いてください";
  if (buttons.length > WRITE_BUTTON_LIMIT)
    return `ボタンは${WRITE_BUTTON_LIMIT}個以下にしてください`;
  for (const [index, button] of buttons.entries()) {
    const problem =
      writeLabelProblem(button.label, WRITE_BUTTON_LABEL_MAX) ??
      buttonValueProblem(type, button.value);
    if (problem) return `ボタン${index + 1}: ${problem}`;
    if (buttons.findIndex((other) => other.value === button.value) !== index)
      return `ボタン${index + 1}: 同じ値のボタンが上にあります`;
  }
  if (write.input) {
    if (type !== "number") return "数値の入力は number の slot だけです";
    const { min, max } = write.input;
    if (!isFinite(min) || !isFinite(max))
      return "入力の下限と上限は半角の数で入れてください";
    if (min > max) return "入力の下限が上限より大きいです";
  }
  return undefined;
}

/** The first problem of a slot's operation, prefixed with where it is. */
export function slotWriteError(slot: EquipmentSlot): string | undefined {
  if (!slot.write) return undefined;
  const problem = slotWriteProblem(slot.type, slot.write);
  return problem ? `${slot.name}の操作: ${problem}` : undefined;
}

/**
 * The first problem of a slot's `scale` and `write.input.step`, without the
 * slot name. The same rules as `validateEquipment` (Rust `validate_slot_scale`).
 */
export function slotScaleProblem(slot: EquipmentSlot): string | undefined {
  const { scale } = slot;
  if (scale !== undefined) {
    if (slot.type !== "number") return "表示の範囲は number の slot だけです";
    if (!scale || typeof scale !== "object") return "表示の範囲が不正です";
    if (!Number.isFinite(scale.min) || !Number.isFinite(scale.max))
      return "表示の範囲の下限と上限は半角の数で入れてください";
    if (scale.unit !== undefined && [...scale.unit].length > SCALE_UNIT_MAX)
      return `単位は${SCALE_UNIT_MAX}文字以内にしてください`;
    if (
      scale.decimals !== undefined &&
      (!Number.isInteger(scale.decimals) ||
        scale.decimals < 0 ||
        scale.decimals > SCALE_DECIMALS_MAX)
    )
      return `小数桁は0〜${SCALE_DECIMALS_MAX}の整数です`;
  }
  const input = slot.write?.input;
  if (
    input?.step !== undefined &&
    !(Number.isFinite(input.step) && input.step > 0)
  )
    return "増減の刻みは正の半角の数で入れてください";
  // The input range itself is reported by `slotWriteProblem` first.
  if (input && !(Number.isFinite(input.min) && Number.isFinite(input.max)))
    return undefined;
  try {
    validateSlotScale(slot);
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
  return undefined;
}

/** The first problem of a slot's scale, prefixed with where it is. */
export function slotScaleError(slot: EquipmentSlot): string | undefined {
  const problem = slotScaleProblem(slot);
  return problem ? `${slot.name}の表示の範囲: ${problem}` : undefined;
}

export const SLOT_LABEL_MAX = 16;
export const SLOT_DESCRIPTION_MAX = 64;
export const FACEPLATE_TEXT_MAX = 6;
/** What each slot type may show on the faceplate (instrument-faceplate §2). */
export const FACEPLATE_SHOWS: Record<SlotType, SlotFaceplate["show"][]> = {
  bool: ["alarm", "lamp"],
  number: ["marker", "hbar"],
  state: ["badge", "text"],
};
export const FACEPLATE_SHOW_LABELS: Record<SlotFaceplate["show"], string> = {
  badge: "状態の札",
  text: "制御の形式の文字",
  alarm: "警報の灯",
  lamp: "モードの灯",
  marker: "棒の印",
  hbar: "横の棒",
};

/**
 * The first problem of a slot's `label`, `description` and `faceplate`,
 * without the slot name (#311 F3). Rules across slots are
 * `slotsFaceplateError`'s.
 */
export function slotFaceplateProblem(slot: EquipmentSlot): string | undefined {
  if (slot.label !== undefined) {
    const problem = writeLabelProblem(slot.label, SLOT_LABEL_MAX, "表示名");
    if (problem) return problem;
  }
  if (slot.description !== undefined) {
    const problem = writeLabelProblem(
      slot.description,
      SLOT_DESCRIPTION_MAX,
      "説明",
    );
    if (problem) return problem;
  }
  const faceplate = slot.faceplate as
    (Partial<Record<"text" | "on", unknown>> & { show: string }) | undefined;
  if (faceplate === undefined) return undefined;
  if (!FACEPLATE_SHOWS[slot.type].some((show) => show === faceplate.show))
    return `${slot.type} の slot では選べない表示です`;
  if (faceplate.show === "alarm" || faceplate.show === "lamp")
    return writeLabelProblem(
      typeof faceplate.text === "string" ? faceplate.text : "",
      FACEPLATE_TEXT_MAX,
      "灯の文字",
    );
  if (faceplate.text !== undefined) return "文字を持てるのは灯だけです";
  if (faceplate.show === "marker" || faceplate.show === "hbar") {
    if (!slot.scale) return "棒の印と横の棒には表示の範囲が要ります";
    if (faceplate.show === "marker" && !faceplate.on)
      return "印を描く棒の slot を選んでください";
  }
  if (faceplate.show !== "marker" && faceplate.on !== undefined)
    return "棒の指定は棒の印だけです";
  return undefined;
}

/** The first problem of a slot's faceplate fields, prefixed with where it is. */
export function slotFaceplateError(slot: EquipmentSlot): string | undefined {
  const problem = slotFaceplateProblem(slot);
  return problem ? `${slot.name}の小窓の表示: ${problem}` : undefined;
}

/** Rules across the slots of one type (`validateSlotFaceplates`). */
export function slotsFaceplateError(
  slots: readonly EquipmentSlot[],
): string | undefined {
  try {
    validateSlotFaceplates(slots);
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
  return undefined;
}

/**
 * The slots a `write.when` of `slot` may name: the other state and bool
 * slots of the same type (`validateSlotWriteConditions`).
 */
export function writeWhenCandidates(
  slot: Pick<EquipmentSlot, "name">,
  slots: readonly EquipmentSlot[],
): EquipmentSlot[] {
  return slots.filter(
    (other) =>
      other.name !== slot.name &&
      (other.type === "state" || other.type === "bool"),
  );
}

/**
 * The first problem of a slot's `write.when` against the slots of its type,
 * without the slot name. The same rules as the schema and
 * `validateSlotWriteConditions` (Rust `validate_slot_write_conditions`).
 */
export function writeWhenProblem(
  slot: EquipmentSlot,
  slots: readonly EquipmentSlot[],
): string | undefined {
  const when = slot.write?.when;
  if (!when) return undefined;
  const target = writeWhenCandidates(slot, slots).find(
    (other) => other.name === when.slot,
  );
  if (!target) return WRITE_WHEN_SLOT_ERROR;
  const values: unknown[] = Array.isArray(when.values) ? when.values : [];
  if (!values.length) return "条件の値を1つ以上選んでください";
  if (values.length > MAX_WRITE_WHEN_VALUES)
    return `条件の値は${MAX_WRITE_WHEN_VALUES}個以下にしてください`;
  if (target.type === "state") {
    if (
      !values.every(
        (value) =>
          typeof value === "number" &&
          Number.isInteger(value) &&
          value >= 0 &&
          value <= STATE_MAX,
      )
    )
      return `状態の値は0〜${STATE_MAX}の整数です`;
    if (new Set(values).size !== values.length)
      return "同じ状態の値が重なっています";
    return undefined;
  }
  return values.length === 1 && typeof values[0] === "boolean"
    ? undefined
    : WRITE_WHEN_VALUES_ERROR;
}

/** The first `write.when` problem of a type's slots, prefixed with the slot. */
export function slotsWriteWhenError(
  slots: readonly EquipmentSlot[],
): string | undefined {
  for (const slot of slots) {
    const problem = writeWhenProblem(slot, slots);
    if (problem) return `${slot.name}の書ける条件: ${problem}`;
  }
  return undefined;
}
