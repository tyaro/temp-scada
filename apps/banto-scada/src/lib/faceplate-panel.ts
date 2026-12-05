import type { EquipmentSlot } from "./equipment";
import { equipmentReadDetails } from "./equipment-read-details";
import type { EquipmentContext } from "./symbol-slots";
import {
  faceplateBars,
  faceplateHBars,
  scaledValueText,
  slotHeading,
  type FaceplateBar,
} from "./faceplate-bars";
import { isModeRow, type OperationRow } from "./operation";
import { definedSlotState, slotStateText } from "./slot-state";
import { isSimulatedSlot, type SlotPresentation } from "./slot-presentation";

/**
 * The equipment faceplate as one narrow column (instrument-faceplate §1,
 * #311 F4b). Steps from the top:
 * 1 tag space and state badge, 2 code and name, 3 alarm lamps, 4 vertical
 * bars with markers, 5 number rows, 6 horizontal bars, 7 mode chooser,
 * 8 mode lamps and the control text. Step 9 (「詳細」) comes with F5.
 *
 * A kind without any `scale` slot is an operation faceplate: steps 1, 2, 3,
 * the operation buttons (step 7) and step 8 only. SCADA never judges an
 * alarm: a lamp only reads its bool slot.
 */
export type FaceplatePanel = {
  kind: "instrument" | "operation";
  code: string;
  name: string;
  badge: FaceplateText | null;
  alarms: FaceplateLamp[];
  bars: FaceplateBar[];
  numbers: FaceplateNumber[];
  hbars: FaceplateBar[];
  /** Operation rows with buttons (bool・state), in declaration order. */
  modes: FaceplateMode[];
  lamps: FaceplateLamp[];
  control: FaceplateText | null;
  /**
   * Operation rows the steps above do not show (a number without `scale`, an
   * unadopted slot…): listed under the faceplate so every write stays reachable.
   */
  others: string[];
};

/**
 * A lamp is lit only by a Good true and unlit only by a Good false; Bad,
 * stale, disconnected and every other state is `unavailable` (marked, never
 * shown as unlit).
 */
export type FaceplateLamp = {
  name: string;
  text: string;
  state: "on" | "off" | "unavailable";
  simulated: boolean;
  /** Tooltip: the lamp text, the slot name and the reading. */
  title: string;
};

/** A state slot's text (badge, control form); `unavailable` unless Good. */
export type FaceplateText = {
  name: string;
  text: string;
  state: "good" | "unavailable";
  simulated: boolean;
  title: string;
};

/** A number row (step 5): every adopted number slot with `scale`. */
export type FaceplateNumber = {
  name: string;
  label: string;
  value: string;
  unit?: string;
  state: SlotPresentation["state"];
  /** A Good value of a simulated source (its `value` reads 「SIM · …」). */
  simulated: boolean;
  /** The slot has an operation row: pressing the row opens its input. */
  operable: boolean;
};

/**
 * A mode row; the panel without operations shows only its text. On an
 * instrument faceplate a state row is a `chooser`: one button reading the
 * current mode opens the choice of modes (§1 step 7). Other rows (an
 * operation faceplate's buttons, a bool row) stack their buttons.
 */
export type FaceplateMode = {
  name: string;
  label: string;
  text: string;
  state: "good" | "unavailable";
  simulated: boolean;
  chooser: boolean;
};

/**
 * What the panel asks the operation parts to draw for one slot: `full` the
 * heading, controls and result (「その他の操作」), `open` an opened step 5
 * row, `status` a closed step 5 row (sending, result and lost-answer notice
 * only), `chooser` a step 7 mode chooser and `stack` step 7 buttons stacked
 * full width.
 */
export type FaceplateControlPart =
  "full" | "open" | "status" | "chooser" | "stack";

type Row = { name: string; display: SlotPresentation };

export function faceplatePanel(
  equipment: { code: string; name: string },
  slots: readonly EquipmentSlot[],
  rows: readonly Row[],
  operations: readonly OperationRow[],
): FaceplatePanel {
  const kind = slots.some((slot) => slot.type === "number" && slot.scale)
    ? "instrument"
    : "operation";
  const shown = (show: string, type: EquipmentSlot["type"]) =>
    rows.flatMap((row) => {
      const slot = slots.find((item) => item.name === row.name);
      return slot?.type === type && slot.faceplate?.show === show
        ? [{ slot, display: row.display }]
        : [];
    });
  const lamps = (show: "alarm" | "lamp") =>
    shown(show, "bool").map(({ slot, display }) =>
      lamp(
        slot,
        display,
        slot.faceplate && "text" in slot.faceplate
          ? slot.faceplate.text
          : slot.name,
      ),
    );
  const operable = new Set(operations.map((row) => row.slotName));
  const modes = operations.filter(isModeRow);
  const numbers: FaceplateNumber[] =
    kind === "instrument"
      ? rows.flatMap((row) => {
          const slot = slots.find((item) => item.name === row.name);
          if (slot?.type !== "number" || !slot.scale) return [];
          const good = row.display.state === "good";
          return [
            {
              name: slot.name,
              label: slotHeading(slot),
              value: scaledValueText(row.display, slot.scale.decimals),
              ...(good && slot.scale.unit !== undefined
                ? { unit: slot.scale.unit }
                : {}),
              state: row.display.state,
              simulated: good && isSimulatedSlot(row.display.provenance),
              operable: operable.has(slot.name),
            },
          ];
        })
      : [];
  const inPanel = new Set([
    ...numbers.filter((row) => row.operable).map((row) => row.name),
    ...modes.map((row) => row.slotName),
  ]);
  const [badge] = shown("badge", "state");
  const [control] = shown("text", "state");
  return {
    kind,
    code: equipment.code,
    name: equipment.name,
    badge: badge ? text(badge.slot, badge.display) : null,
    alarms: lamps("alarm"),
    bars: kind === "instrument" ? faceplateBars(slots, rows) : [],
    numbers,
    hbars: kind === "instrument" ? faceplateHBars(slots, rows) : [],
    modes: modes.map((row) => {
      const slot = slots.find((item) => item.name === row.slotName);
      const display = rows.find((item) => item.name === row.slotName)?.display;
      const chooser = kind === "instrument" && row.slotType === "state";
      return slot && display
        ? { label: row.label, chooser, ...text(slot, display) }
        : {
            name: row.slotName,
            label: row.label,
            text: "未採用",
            state: "unavailable" as const,
            simulated: false,
            chooser,
          };
    }),
    lamps: lamps("lamp"),
    control: control ? text(control.slot, control.display) : null,
    others: operations
      .filter((row) => !inPanel.has(row.slotName))
      .map((row) => row.slotName),
  };
}

function readingText(display: SlotPresentation) {
  return display.state === "good"
    ? display.text
    : `${display.label}${display.reason ? ` · ${display.reason}` : ""}`;
}

function lamp(
  slot: EquipmentSlot,
  display: SlotPresentation,
  text: string,
): FaceplateLamp {
  const state =
    display.state === "good" && display.value.type === "bool"
      ? display.value.value
        ? "on"
        : "off"
      : "unavailable";
  return {
    name: slot.name,
    text,
    state,
    simulated: display.state === "good" && isSimulatedSlot(display.provenance),
    title: `${text} · ${slotHeading(slot)} · ${readingText(display)}`,
  };
}

/** A state (or bool) slot's text: the `stateDisplay` / `boolDisplay` label when Good. */
function text(slot: EquipmentSlot, display: SlotPresentation): FaceplateText {
  const good = display.state === "good";
  const evaluation = good ? definedSlotState(slot, display) : undefined;
  return {
    name: slot.name,
    text: good
      ? evaluation
        ? slotStateText(evaluation)
        : display.text
      : display.label,
    state: good ? "good" : "unavailable",
    simulated: good && isSimulatedSlot(display.provenance),
    title: `${slotHeading(slot)} · ${readingText(display)}`,
  };
}

/** The panel of one equipment, or undefined when it or its kind is missing. */
export function equipmentFaceplatePanel(
  equipmentId: string,
  context: EquipmentContext,
  operations: readonly OperationRow[],
): FaceplatePanel | undefined {
  const details = equipmentReadDetails(equipmentId, context);
  return details
    ? faceplatePanel(
        details.equipment,
        details.type.slots,
        details.rows,
        operations,
      )
    : undefined;
}
