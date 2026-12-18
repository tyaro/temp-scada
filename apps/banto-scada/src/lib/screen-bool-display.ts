import type { EquipmentSlot } from "./equipment";
import type { Project, TextBoolDisplay, TextStateDisplay } from "./project";
import type { SlotProvenance } from "./read-slot-session";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import {
  evaluateSlotState,
  slotStateText,
  type SlotStateEvaluation,
} from "./slot-state";
import type { NumericReading } from "./tag-presentation";
import type { StateBlink } from "./state-blink";

/** A Good reading without a recorded origin is a real one, never simulated. */
const NO_PROVENANCE: SlotProvenance = {
  catalogRevision: 0,
  runId: null,
  collectionMode: "configured",
  valueSource: "real",
  sourceTimestampMs: 0,
};

/**
 * A screen-level tag reading as a bool (or state) slot reading. Only a Good bit tag is a
 * Good bool; a Good number, a non-finite number and every other state keep
 * their own unavailable reason (a number is never read as a bool).
 */
export function readingAsBoolSlot(reading?: NumericReading): SlotPresentation {
  if (!reading) return slotPresentation("disconnected");
  if (reading.state !== "resolved") return slotPresentation(reading.state);
  const origin = reading.provenance ? { provenance: reading.provenance } : {};
  if (reading.quality !== "good")
    return { ...slotPresentation(reading.quality), ...origin };
  const provenance = reading.provenance ?? NO_PROVENANCE;
  if (reading.boolValue !== undefined)
    return {
      state: "good",
      label: "Good",
      text: String(reading.boolValue),
      value: { type: "bool", value: reading.boolValue },
      provenance,
    };
  if (
    reading.boolValue === undefined &&
    reading.numericValue !== null &&
    Number.isFinite(reading.numericValue)
  )
    return {
      state: "good",
      label: "Good",
      text: String(reading.numericValue),
      value: { type: "number", value: reading.numericValue },
      provenance,
    };
  return slotPresentation("invalid");
}

/** Same word as the alarm banner and the trend use for a tag of the wrong type. */
const SCREEN_TYPE_MISMATCH = "-- · 型不一致";

export interface ScreenBoolPresentation {
  evaluation: SlotStateEvaluation;
  text: string;
  /** The definition's color for a known bool, `unknownColor` for anything else. */
  color: string;
  /** The known state's blink (#310); never present for an unknown reading. */
  blink?: StateBlink;
}

/**
 * Evaluates a screen Text's `boolDisplay` with the bool slot rule (A2). A
 * reading that is not a Good bool shows its reason and `unknownColor`; a
 * previous or false color is never substituted.
 */
export function presentScreenBool(
  display: TextBoolDisplay,
  reading?: NumericReading,
): ScreenBoolPresentation {
  const slot: EquipmentSlot = {
    name: "",
    type: "bool",
    direction: "read",
    boolDisplay: { true: display.true, false: display.false },
  };
  const evaluated = evaluateSlotState(slot, readingAsBoolSlot(reading))!;
  // A screen Text binds a tag, not a slot: a number tag is a tag type mismatch.
  const evaluation: SlotStateEvaluation =
    evaluated.state === "unknown" && evaluated.reason === "typeMismatch"
      ? { ...evaluated, text: SCREEN_TYPE_MISMATCH }
      : evaluated;
  return {
    evaluation,
    ...(evaluation.state === "known" && evaluation.blink
      ? { blink: evaluation.blink }
      : {}),
    text: slotStateText(evaluation),
    color:
      evaluation.state === "known"
        ? (evaluation.color ?? display.unknownColor)
        : display.unknownColor,
  };
}

/** A screen Text's state display shown as its own state, never as a raw value. */
export type ScreenStatePresentation = ScreenBoolPresentation;

/**
 * Evaluates a screen Text's `stateDisplay` with the state slot rule (#598 D6).
 * A Good integer matches the rows (`otherwise` when none matches); a bool or a
 * non-integer number is a tag type mismatch; any other reading shows its reason
 * and `unknownColor`, and never blinks.
 */
export function presentScreenState(
  display: TextStateDisplay,
  reading?: NumericReading,
): ScreenStatePresentation {
  const slot: EquipmentSlot = {
    name: "",
    type: "state",
    direction: "read",
    stateDisplay: {
      source: display.source,
      rows: display.rows,
      otherwise: display.otherwise,
    },
  };
  const presentation = readingAsBoolSlot(reading);
  const evaluated = evaluateSlotState(slot, presentation)!;
  const mismatch =
    evaluated.state === "unknown" &&
    (evaluated.reason === "typeMismatch" ||
      // A Good finite number that is not a safe integer cannot be a state.
      (evaluated.reason === "invalid" && presentation.state === "good"));
  const evaluation: SlotStateEvaluation = mismatch
    ? {
        state: "unknown",
        reason: "typeMismatch",
        text: SCREEN_TYPE_MISMATCH,
        simulated: evaluated.simulated,
      }
    : evaluated;
  return {
    evaluation,
    ...(evaluation.state === "known" && evaluation.blink
      ? { blink: evaluation.blink }
      : {}),
    text: slotStateText(evaluation),
    color:
      evaluation.state === "known"
        ? (evaluation.color ?? display.unknownColor)
        : display.unknownColor,
  };
}

/**
 * Where nothing is read (the edit canvas and minimap, #598 D3 C), a Text with a
 * bool or state display shows its own `text` in `unknownColor`, so 50-80 boxes
 * stay distinguishable while they are placed. Undefined for any other Text.
 */
export function readlessScreenDisplay(
  shape: Project["screens"][number]["objects"][number]["shape"],
): { text: string; color: string } | undefined {
  if (shape.type !== "text" || !shape.binding) return undefined;
  const display = shape.boolDisplay ?? shape.stateDisplay;
  return display
    ? { text: shape.text, color: display.unknownColor }
    : undefined;
}

/**
 * Meaning checks of a screen Text's `boolDisplay` / `stateDisplay` after the
 * schema, with the same reasons as Rust's `Project::from_json`. `unknownColor`
 * must differ from every state color (as the shape's `boolColor`, #343;
 * case-insensitive), and state rows must not repeat a value (bit).
 */
export function validateScreenTextDisplays(project: Project) {
  for (const screen of project.screens)
    for (const object of screen.objects) {
      const shape = object.shape;
      if (shape.type !== "text") continue;
      if (shape.boolDisplay) {
        const { true: on, false: off, unknownColor } = shape.boolDisplay;
        const unknown = unknownColor.toLowerCase();
        if ([on, off].some((label) => label.color.toLowerCase() === unknown))
          throw new Error("取得不能の色は真・偽の色と別の色にしてください");
      }
      const state = shape.stateDisplay;
      if (!state) continue;
      const matches = new Set(state.rows.map((row) => row.match));
      if (matches.size !== state.rows.length)
        throw new Error("状態の行の値（ビット）が重複しています");
      const unknown = state.unknownColor.toLowerCase();
      if (
        [...state.rows, state.otherwise].some(
          (label) => label.color.toLowerCase() === unknown,
        )
      )
        throw new Error(
          "取得不能の色は状態の行・該当なしの色と別の色にしてください",
        );
    }
}
