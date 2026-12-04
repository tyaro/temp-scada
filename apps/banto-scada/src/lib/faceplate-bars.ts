import type { EquipmentSlot } from "./equipment";
import { levelFromSlot, type LevelDisplay } from "./level";
import { isSimulatedSlot, type SlotPresentation } from "./slot-presentation";
import { formatNumber } from "./tag-presentation";

/** The faceplate shows at most this many bars; later `scale` slots stay rows only. */
export const FACEPLATE_BAR_LIMIT = 4;

/** One vertical bar of the equipment faceplate (#311 F1b-1). */
export type FaceplateBar = {
  name: string;
  /** The slot's operation label, else the slot name. */
  heading: string;
  /** The value under the bar; `scale.decimals` digits when set. */
  value: string;
  unit?: string;
  /** Fill, missing and out-of-range marks: the same rule as a level. */
  level: LevelDisplay;
};

/**
 * Bars of the adopted rows (already in slot declaration order) whose slot is a
 * number with `scale`, up to `FACEPLATE_BAR_LIMIT`. The fill and its marks
 * come from `levelFromSlot`, so a Bad, stale, disconnected or out-of-range
 * value never looks like a real reading.
 */
export function faceplateBars(
  slots: readonly EquipmentSlot[],
  rows: readonly { name: string; display: SlotPresentation }[],
): FaceplateBar[] {
  const bars: FaceplateBar[] = [];
  for (const row of rows) {
    if (bars.length === FACEPLATE_BAR_LIMIT) break;
    const slot = slots.find((item) => item.name === row.name);
    if (slot?.type !== "number" || !slot.scale) continue;
    const { scale } = slot;
    const level = levelFromSlot(scale, row.display);
    bars.push({
      name: slot.name,
      heading: slot.write?.label ?? slot.name,
      value: barValue(row.display, scale.decimals),
      ...(scale.unit === undefined ? {} : { unit: scale.unit }),
      level,
    });
  }
  return bars;
}

/** `scale.decimals` digits for a Good number; otherwise the row's own text. */
function barValue(display: SlotPresentation, decimals?: number) {
  if (
    decimals === undefined ||
    display.state !== "good" ||
    display.value.type !== "number" ||
    !Number.isFinite(display.value.value)
  )
    return display.text;
  const text = formatNumber(display.value.value, { decimals });
  return isSimulatedSlot(display.provenance) ? `SIM · ${text}` : text;
}
