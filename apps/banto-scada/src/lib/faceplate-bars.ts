import type { EquipmentSlot, SlotScale } from "./equipment";
import { levelFromSlot, type LevelDisplay } from "./level";
import { isSimulatedSlot, type SlotPresentation } from "./slot-presentation";
import { formatNumber } from "./tag-presentation";

/** The faceplate shows at most this many bars; later `scale` slots stay rows only. */
export const FACEPLATE_BAR_LIMIT = 4;

/**
 * A mark beside a bar (`faceplate.show: "marker"`, #311 F4b): the slot's
 * value drawn on the scale of the bar it is `on`, with the level's rule, so
 * a Bad, stale or out-of-range value is marked instead of placed.
 */
export type FaceplateMarker = {
  name: string;
  heading: string;
  value: string;
  level: LevelDisplay;
};

/** One bar of the equipment faceplate (#311 F1b-1, F4b). */
export type FaceplateBar = {
  name: string;
  /** The slot's `label`, else its operation label, else the slot name. */
  heading: string;
  /** The value under the bar; `scale.decimals` digits when set. */
  value: string;
  unit?: string;
  /** Fill, missing and out-of-range marks: the same rule as a level. */
  level: LevelDisplay;
  /** Marker slots drawn on this bar's scale, in declaration order. */
  markers: FaceplateMarker[];
};

type Row = { name: string; display: SlotPresentation };

/** The name the faceplate shows for a slot (instrument-faceplate §2 `label`). */
export function slotHeading(slot: EquipmentSlot): string {
  return slot.label ?? slot.write?.label ?? slot.name;
}

/**
 * Vertical bars of the adopted rows (already in slot declaration order) whose
 * slot is a number with `scale`, up to `FACEPLATE_BAR_LIMIT`. Marker and
 * horizontal-bar slots are not vertical bars: a marker is drawn on the bar of
 * its `on` slot and an `hbar` has its own row (`faceplateHBars`). The fill and
 * its marks come from `levelFromSlot`, so a Bad, stale, disconnected or
 * out-of-range value never looks like a real reading.
 */
export function faceplateBars(
  slots: readonly EquipmentSlot[],
  rows: readonly Row[],
): FaceplateBar[] {
  const bars: FaceplateBar[] = [];
  for (const row of rows) {
    if (bars.length === FACEPLATE_BAR_LIMIT) break;
    const slot = slots.find((item) => item.name === row.name);
    if (slot?.type !== "number" || !slot.scale) continue;
    const show = slot.faceplate?.show;
    if (show === "marker" || show === "hbar") continue;
    bars.push(bar(slot, slot.scale, row, slots, rows));
  }
  return bars;
}

/** Horizontal bars (`faceplate.show: "hbar"`) of the adopted rows, in order. */
export function faceplateHBars(
  slots: readonly EquipmentSlot[],
  rows: readonly Row[],
): FaceplateBar[] {
  return rows.flatMap((row) => {
    const slot = slots.find((item) => item.name === row.name);
    return slot?.type === "number" &&
      slot.scale &&
      slot.faceplate?.show === "hbar"
      ? [bar(slot, slot.scale, row, slots, rows)]
      : [];
  });
}

function bar(
  slot: EquipmentSlot,
  scale: SlotScale,
  row: Row,
  slots: readonly EquipmentSlot[],
  rows: readonly Row[],
): FaceplateBar {
  return {
    name: slot.name,
    heading: slotHeading(slot),
    value: scaledValueText(row.display, scale.decimals),
    ...(scale.unit === undefined ? {} : { unit: scale.unit }),
    level: levelFromSlot(scale, row.display),
    markers: rows.flatMap((other) => {
      const marker = slots.find((item) => item.name === other.name);
      if (
        marker?.faceplate?.show !== "marker" ||
        marker.faceplate.on !== slot.name
      )
        return [];
      return [
        {
          name: marker.name,
          heading: slotHeading(marker),
          value: scaledValueText(other.display, marker.scale?.decimals),
          // The marker is placed on the scale of the bar it is on.
          level: levelFromSlot(scale, other.display),
        },
      ];
    }),
  };
}

/** `scale.decimals` digits for a Good number; otherwise the row's own text. */
export function scaledValueText(display: SlotPresentation, decimals?: number) {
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
