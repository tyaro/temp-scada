import type { EquipmentSlot } from "./equipment";
import type {
  Project,
  ShapeLabel,
  TextBoolDisplay,
  TextStateDisplay,
} from "./project";
import type { SlotProvenance } from "./read-slot-session";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import {
  evaluateSlotState,
  slotStateText,
  type SlotStateEvaluation,
} from "./slot-state";
import type { NumericReading, TagReadings } from "./tag-presentation";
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

/** An area shape's label as drawn (#598 S3). */
export interface ShapeLabelPresentation {
  text: string;
  color: string;
  /** The known state's blink; never present for an unknown or readless label. */
  blink?: StateBlink;
  textTranslations?: ShapeLabel["textTranslations"];
  /** The reason text (e.g. "-- · 未接続") when the label's tag cannot be shown. */
  unavailable?: string;
}

/**
 * Resolves an area shape's label in the same order as a screen Text (#598):
 * without a display it is `label.text` in `label.color`; where nothing is read
 * (`readless`: the edit canvas, minimap, thumbnails, D3 C) it is `label.text`
 * in `unknownColor`; otherwise `presentScreenBool` / `presentScreenState`. The
 * display's color wins over `label.color` (and over a placement's single color,
 * which never paints a label).
 */
export function presentShapeLabel(
  label: ShapeLabel,
  readings: TagReadings | undefined,
  readless: boolean,
): ShapeLabelPresentation {
  const display = label.boolDisplay ?? label.stateDisplay;
  if (!label.binding || !display)
    return { text: label.text, color: label.color };
  if (readless) return { text: label.text, color: display.unknownColor };
  const reading = readings?.get(label.binding.externalName);
  const shown = label.boolDisplay
    ? presentScreenBool(label.boolDisplay, reading)
    : presentScreenState(label.stateDisplay!, reading);
  return {
    text: shown.text,
    ...(shown.evaluation.state === "known" && shown.evaluation.textTranslations
      ? { textTranslations: shown.evaluation.textTranslations }
      : {}),
    color: shown.color,
    ...(shown.blink ? { blink: shown.blink } : {}),
    ...(shown.evaluation.state === "unknown"
      ? { unavailable: shown.text }
      : {}),
  };
}

/**
 * Meaning checks of a screen Text's `boolDisplay` / `stateDisplay` and of an
 * area shape label's displays (#598 S3) after the schema, with the same reasons
 * as Rust's `Project::from_json`. A `stateDisplay`'s `unknownColor` must differ
 * from every state color (case-insensitive) and its rows must not repeat a value
 * (bit). A Text's older `boolDisplay` is not rejected for a same color (saved
 * projects keep opening; the Inspector warns), but a label's `boolDisplay` is
 * new, so it is rejected like the shape's `boolColor` (#343).
 */
export function validateScreenTextDisplays(project: Project) {
  for (const screen of project.screens)
    for (const object of screen.objects) {
      const shape = object.shape;
      if (shape.type === "text") {
        if (shape.stateDisplay) validateStateDisplay(shape.stateDisplay);
        continue;
      }
      const label = "label" in shape ? shape.label : undefined;
      if (!label || typeof label !== "object") continue;
      if (label.stateDisplay) validateStateDisplay(label.stateDisplay);
      const bool = label.boolDisplay;
      if (bool) {
        const unknown = bool.unknownColor.toLowerCase();
        if (
          [bool.true, bool.false].some(
            (state) => state.color.toLowerCase() === unknown,
          )
        )
          throw new Error("取得不能の色は真・偽の色と別の色にしてください");
      }
    }
}

function validateStateDisplay(state: TextStateDisplay) {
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
