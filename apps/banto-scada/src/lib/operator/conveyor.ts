import type { Point } from "../project";

export interface Conveyor {
  id: string;
  count: number;
  points: Point[];
  inputs: { presence: string; cargo: string; state: string };
  colors: Record<string, string>;
}
export interface Cargo {
  date: string;
  number: string;
}
export interface SectionSelection {
  objectId: string;
  section: number;
  acquisition: string | null;
  cargo: Cargo | null;
}
export interface SectionChannel {
  acquisition: string;
  values: { quality: string; value: unknown }[];
}
export type SectionArrays = Record<string, SectionChannel>;
export function centers(points: Point[], count: number): Point[] {
  if (!Number.isInteger(count) || count < 1 || count > 150) return [];
  const segments = points
    .slice(1)
    .map((end, i) => {
      const start = points[i];
      return {
        start,
        end,
        length: Math.hypot(end.x - start.x, end.y - start.y),
      };
    })
    .filter((segment) => segment.length > 0);
  const total = segments.reduce((sum, segment) => sum + segment.length, 0);
  if (!Number.isFinite(total) || !total) return [];
  let index = 0,
    offset = 0;
  return Array.from({ length: count }, (_, i) => {
    const distance = ((i + 0.5) * total) / count;
    while (
      index < segments.length - 1 &&
      distance > offset + segments[index].length
    )
      offset += segments[index++].length;
    const { start, end, length } = segments[index];
    const t = (distance - offset) / length;
    return {
      x: start.x + t * (end.x - start.x),
      y: start.y + t * (end.y - start.y),
    };
  });
}
function readCargo(value: unknown): Cargo | null {
  if (
    !value ||
    typeof value !== "object" ||
    !("date" in value) ||
    typeof value.date !== "string" ||
    !/^\d{4}-\d{2}-\d{2}$/.test(value.date) ||
    !("number" in value)
  )
    return null;
  const n = value.number;
  if (typeof n === "string" && n.trim().length > 0)
    return { date: value.date, number: n };
  if (typeof n === "number" && Number.isSafeInteger(n))
    return { date: value.date, number: String(n) };
  return null;
}
export function readSections(layout: Conveyor, arrays: SectionArrays) {
  const { presence, cargo, state } = layout.inputs;
  const [p, c, s] = [presence, cargo, state].map((key) =>
    Object.hasOwn(arrays, key) ? arrays[key] : undefined,
  );
  const acquisition =
    typeof p?.acquisition === "string" &&
    p.acquisition.trim() &&
    p.acquisition === c?.acquisition &&
    p.acquisition === s?.acquisition
      ? p.acquisition
      : null;
  return centers(layout.points, layout.count).map((point, i) => {
    const a = p?.values?.[i],
      b = c?.values?.[i],
      d = s?.values?.[i];
    const valid =
      acquisition &&
      a?.quality === "good" &&
      b?.quality === "good" &&
      d?.quality === "good";
    const stateCode = d?.value;
    const color =
      typeof stateCode === "number" && Number.isSafeInteger(stateCode)
        ? layout.colors[String(stateCode)]
        : undefined;
    const cargoIdentity = valid && a.value === true ? readCargo(b.value) : null;
    const occupied = !!cargoIdentity && !!color;
    const empty = valid && a.value === false && b.value === null;
    return {
      point,
      section: i + 1,
      acquisition: valid ? acquisition : null,
      cargo: occupied ? cargoIdentity : null,
      status: occupied ? "occupied" : empty ? "empty" : "unknown",
      color: occupied ? color : empty ? "#526773" : "#74643a",
    };
  });
}
export function sameCargo(a: Cargo | null, b: Cargo | null) {
  return !!a && !!b && a.date === b.date && a.number === b.number;
}
