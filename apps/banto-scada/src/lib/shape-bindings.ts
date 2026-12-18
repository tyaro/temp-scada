import type { ScreenObject, TagBinding } from "./project";
import { tableCellBindings, tableCellSlotNames } from "./table";

/** Shapes that read one value: a Text and a level. */
type ReadingShape = Extract<ScreenObject["shape"], { type: "text" | "level" }>;

function readingShape(shape: ScreenObject["shape"]): ReadingShape | undefined {
  return shape.type === "text" || shape.type === "level" ? shape : undefined;
}

/**
 * The tags a screen shape reads directly: none or one for a Text or level, the
 * fill's tag (#343 `boolColor`) of a rectangle, ellipse, polygon or polyline
 * followed by the area shape's label tag (#598 S3 `label.binding`, kept even
 * when it is the same tag), and every bound cell of a table (row by row).
 * The returned objects are the Project's own, so a replacement can rename them.
 */
export function shapeTagBindings(shape: ScreenObject["shape"]): TagBinding[] {
  if (shape.type === "table") return tableCellBindings(shape);
  const reading = readingShape(shape);
  if (reading) return reading.binding ? [reading.binding] : [];
  if (
    shape.type !== "rectangle" &&
    shape.type !== "ellipse" &&
    shape.type !== "polygon" &&
    shape.type !== "polyline"
  )
    return [];
  const label = shape.type === "polyline" ? undefined : shape.label?.binding;
  return [shape.binding, label].filter(
    (binding): binding is TagBinding => binding !== undefined,
  );
}

/**
 * The slots a shape inside a shared Symbol reads: none or one for a Text,
 * level or switch, and every slot-bound cell of a table (row by row, repeats kept).
 */
export function shapeSlotNames(shape: ScreenObject["shape"]): string[] {
  if (shape.type === "table") return tableCellSlotNames(shape);
  if (shape.type === "switch") return [shape.slotBinding.slotName];
  const slotName = readingShape(shape)?.slotBinding?.slotName;
  return slotName === undefined ? [] : [slotName];
}
