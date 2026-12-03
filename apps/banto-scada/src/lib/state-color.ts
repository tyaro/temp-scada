import {
  isAreaShape,
  type Project,
  type Screen,
  type ScreenObject,
  type SymbolDefinition,
} from "./project";
import { presentScreenBool } from "./screen-bool-display";
import type { TagReadings } from "./tag-presentation";
import { isStateSlotType, type EquipmentSlot } from "./equipment";
import { evaluateSlotState } from "./slot-state";
import type { StateBlink } from "./state-blink";
import {
  resolveBoolColorPaint,
  type BoolColorUnavailable,
} from "./bool-color-paint";
import {
  resolveSymbolSlot,
  symbolEquipmentSlot,
  type EquipmentContext,
  type SlotPresentation,
} from "./symbol-slots";
/** Shown when a follower's source Text is missing or invalid (fail closed). */
export const UNRESOLVED_STATE_COLOR = "#64748b";
export function supportsStateColor(object: ScreenObject): boolean {
  const shape = object.shape;
  return (
    shape.type === "polyline" ||
    (isAreaShape(shape) &&
      shape.paint.fill.enabled &&
      shape.paint.fill.paint.type === "solid")
  );
}
/** A screen's own Text with a tag and `boolDisplay` (A6-3). */
export function isScreenStateSource(object: ScreenObject): boolean {
  return (
    object.shape.type === "text" &&
    !!object.shape.boolDisplay &&
    !!object.shape.binding
  );
}
/**
 * Texts a follower may name on the same owner: a state-colored slot Text in a
 * shared definition, a bound `boolDisplay` Text directly on a screen.
 */
export function stateColorSources(owner: SymbolDefinition | Screen) {
  if ("background" in owner) return owner.objects.filter(isScreenStateSource);
  const definition = owner;
  return definition.objects.filter(
    (object) =>
      object.shape.type === "text" &&
      object.shape.stateColors &&
      definition.readSlots?.some(
        (slot) =>
          slot.name ===
            (object.shape.type === "text"
              ? object.shape.slotBinding?.slotName
              : undefined) && isStateSlotType(slot.type),
      ),
  );
}
export function stateColorUsages(
  owner: SymbolDefinition | Screen,
  textId: string,
) {
  return owner.objects.filter(
    (object) =>
      "stateColor" in object.shape &&
      object.shape.stateColor?.textId === textId,
  );
}
export function validateStateColors(project: Project) {
  for (const owner of [...project.screens, ...project.symbols]) {
    const sources = new Set(
      stateColorSources(owner).map((source) => source.id),
    );
    for (const object of owner.objects) {
      if (!("stateColor" in object.shape) || !object.shape.stateColor) continue;
      if (!sources.has(object.shape.stateColor.textId))
        throw new Error(
          "状態色の配色元Textが見つからないか、状態の色に従うTextではありません",
        );
      if (!supportsStateColor(object))
        throw new Error(
          "状態色の追従には有効な単色塗りが必要です。先に追従を解除してください。",
        );
    }
  }
}
/**
 * A resolved state color and, while the state blinks, its blink (#310).
 * `color` undefined keeps the normal color; `blink` never accompanies an
 * unknown (unavailable) state, so the unknown color is always shown steady.
 */
export interface StatePaint {
  color: string | undefined;
  blink?: StateBlink;
  /** 図形・線の bit の色が取得不能のとき（#343）。印と `<title>` の理由。 */
  unavailable?: BoolColorUnavailable;
}
const NO_PAINT: StatePaint = { color: undefined };

/**
 * Paint of a Text that follows its slot's state colors. A known state with a
 * defined color gives that color; a known state without one (a bool slot
 * without `boolDisplay`) gives undefined, meaning the normal color. Anything
 * else (no equipment, unassigned, Bad, type mismatch, no definition) gives
 * `unknownColor`; a previous or false color is never substituted.
 */
export function stateTextPaint(
  text: ScreenObject,
  definition: SymbolDefinition,
  equipmentId?: string,
  context?: EquipmentContext,
): StatePaint {
  if (text.shape.type !== "text" || !text.shape.stateColors) return NO_PAINT;
  const { unknownColor } = text.shape.stateColors;
  const slotName = text.shape.slotBinding?.slotName;
  if (slotName === undefined) return { color: unknownColor };
  return slotStatePaint(
    unknownColor,
    symbolEquipmentSlot(definition, slotName, equipmentId, context),
    resolveSymbolSlot(definition, slotName, equipmentId, context),
  );
}
export function stateTextColor(
  text: ScreenObject,
  definition: SymbolDefinition,
  equipmentId?: string,
  context?: EquipmentContext,
): string | undefined {
  return stateTextPaint(text, definition, equipmentId, context).color;
}
/**
 * The state paint rule shared by a Text and a table cell: a known state gives
 * its color (undefined = the normal color) and blink, anything else
 * `unknownColor` without blink.
 */
export function slotStatePaint(
  unknownColor: string,
  slot: EquipmentSlot | undefined,
  display: SlotPresentation,
): StatePaint {
  const evaluation = slot ? evaluateSlotState(slot, display) : undefined;
  if (evaluation?.state !== "known") return { color: unknownColor };
  return evaluation.blink
    ? { color: evaluation.color, blink: evaluation.blink }
    : { color: evaluation.color };
}
export function slotStateColor(
  unknownColor: string,
  slot: EquipmentSlot | undefined,
  display: SlotPresentation,
): string | undefined {
  return slotStatePaint(unknownColor, slot, display).color;
}
/**
 * Paint override for a state-following Text or a follower shape; an undefined
 * color keeps the object's normal color. A follower resolves exactly as its
 * source Text (the same blink on the same beat), and a missing source never
 * falls back to a normal authored color.
 */
export function resolveStatePaint(
  object: ScreenObject,
  definition: SymbolDefinition,
  equipmentId?: string,
  context?: EquipmentContext,
): StatePaint {
  if (object.shape.type === "text")
    return stateTextPaint(object, definition, equipmentId, context);
  if (!("stateColor" in object.shape) || !object.shape.stateColor)
    return NO_PAINT;
  const reference = object.shape.stateColor;
  const source = definition.objects.find(
    (item) => item.id === reference.textId,
  );
  if (
    source?.shape.type !== "text" ||
    !source.shape.stateColors ||
    !source.shape.slotBinding
  )
    return { color: UNRESOLVED_STATE_COLOR };
  return stateTextPaint(source, definition, equipmentId, context);
}
export function resolveStateColor(
  object: ScreenObject,
  definition: SymbolDefinition,
  equipmentId?: string,
  context?: EquipmentContext,
): string | undefined {
  return resolveStatePaint(object, definition, equipmentId, context).color;
}
/**
 * Paint of a screen-level follower (A6-3): the source Text's `boolDisplay`
 * rule (a Good bit tag gives its defined color and blink, anything else
 * `unknownColor`); a missing or invalid source never keeps the authored color.
 * The color is undefined when the object does not follow.
 */
export function resolveScreenStatePaint(
  object: ScreenObject,
  screenObjects: readonly ScreenObject[] | undefined,
  readings?: TagReadings,
): StatePaint {
  const own = resolveBoolColorPaint(object, readings);
  if (own) return own;
  if (!("stateColor" in object.shape) || !object.shape.stateColor)
    return NO_PAINT;
  const reference = object.shape.stateColor;
  const source = screenObjects?.find((item) => item.id === reference.textId);
  if (
    !source ||
    source.shape.type !== "text" ||
    !source.shape.boolDisplay ||
    !source.shape.binding
  )
    return { color: UNRESOLVED_STATE_COLOR };
  const presented = presentScreenBool(
    source.shape.boolDisplay,
    readings?.get(source.shape.binding.externalName),
  );
  return presented.blink
    ? { color: presented.color, blink: presented.blink }
    : { color: presented.color };
}
export function resolveScreenStateColor(
  object: ScreenObject,
  screenObjects: readonly ScreenObject[] | undefined,
  readings?: TagReadings,
): string | undefined {
  return resolveScreenStatePaint(object, screenObjects, readings).color;
}
