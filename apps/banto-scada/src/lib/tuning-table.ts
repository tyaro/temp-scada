import type { EquipmentSlot } from "./equipment";
import { equipmentReadDetails } from "./equipment-read-details";
import { scaledValueText, slotHeading } from "./faceplate-bars";
import { definedSlotState, slotStateText } from "./slot-state";
import type { SlotPresentation } from "./slot-presentation";
import type { EquipmentContext } from "./symbol-slots";

/** チューニングの窓の表のタブ（instrument-faceplate §3、#311 F5a）。 */
export type TuningTab = "basic" | "all";

/** 項目の表の 1 行。表は読むだけ（セルからの書込みは F5b）。 */
export type TuningRow = {
  /** 1 から数えるタブの中の番号。 */
  no: number;
  name: string;
  /** slot の `label`（無ければ書込みの表示名・name）。 */
  label: string;
  /** 今の読取の表示の文字。Good でない値は表示の規則のまま（取得不能など）。 */
  value: string;
  unit?: string;
  state: SlotPresentation["state"];
  description?: string;
};

export type TuningTable = {
  /** 既定のタブ。`scale` を持つ slot が 1 つも無い機器は「全体」。 */
  initialTab: TuningTab;
  basic: TuningRow[];
  all: TuningRow[];
};

/** 「基本」: `scale` を持つ number slot と、`write.input` を持つ slot。 */
export function isBasicTuningSlot(slot: EquipmentSlot) {
  return (slot.type === "number" && !!slot.scale) || !!slot.write?.input;
}

function valueText(slot: EquipmentSlot, display: SlotPresentation) {
  if (slot.type === "number")
    return scaledValueText(display, slot.scale?.decimals);
  if (display.state !== "good") return display.text;
  const evaluation = definedSlotState(slot, display);
  return evaluation ? slotStateText(evaluation) : display.text;
}

/** 機器の採用した slot から、基本と全体の行を宣言の順で作る。機器か種別が無ければ undefined。 */
export function equipmentTuningTable(
  equipmentId: string,
  context: EquipmentContext,
): TuningTable | undefined {
  const details = equipmentReadDetails(equipmentId, context);
  if (!details) return undefined;
  const entries = details.rows.flatMap((row) => {
    const slot = details.type.slots.find((item) => item.name === row.name);
    return slot ? [{ slot, display: row.display }] : [];
  });
  const rows = (list: typeof entries): TuningRow[] =>
    list.map(({ slot, display }, index) => ({
      no: index + 1,
      name: slot.name,
      label: slotHeading(slot),
      value: valueText(slot, display),
      ...(display.state === "good" && slot.scale?.unit !== undefined
        ? { unit: slot.scale.unit }
        : {}),
      state: display.state,
      ...(slot.description !== undefined
        ? { description: slot.description }
        : {}),
    }));
  const hasScale = details.type.slots.some(
    (slot) => slot.type === "number" && !!slot.scale,
  );
  return {
    initialTab: hasScale ? "basic" : "all",
    basic: rows(entries.filter(({ slot }) => isBasicTuningSlot(slot))),
    all: rows(entries),
  };
}
