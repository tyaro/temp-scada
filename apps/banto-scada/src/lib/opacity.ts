import { isAreaShape, type ScreenObject } from "./project";
/** Color alpha for compound line/arrow, text and monochrome Symbol is applied after compositing. */
export function compositedOpacity(object: ScreenObject): number | undefined {
  const shape = object.shape;
  const colorAlpha =
    shape.type === "image" ||
    shape.type === "screenView" ||
    shape.type === "navButton" ||
    shape.type === "pageList" ||
    shape.type === "alarmBadge" ||
    shape.type === "alarmBanner" ||
    shape.type === "eventList" ||
    shape.type === "switch" ||
    isAreaShape(shape) ||
    shape.type === "level" ||
    shape.type === "table" ||
    (shape.type === "symbol" && shape.colorMode === "definition")
      ? undefined
      : object.colorAlpha;
  return object.opacity === undefined && colorAlpha === undefined
    ? undefined
    : (object.opacity ?? 1) * (colorAlpha ?? 1);
}
