/** Canonical editor/import text: preserve spaces and blank lines, normalize separators to LF. */
export const normalizeTextNewlines = (text: string): string =>
  text.replace(/\r\n|[\r\u2028\u2029]/gu, "\n");
const record = (value: unknown): Record<string, unknown> | null =>
  value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
function normalizeOwner(owner: Record<string, unknown>) {
  if (typeof owner.text === "string")
    owner.text = normalizeTextNewlines(owner.text);
  const translations = record(owner.textTranslations);
  if (translations)
    for (const [key, value] of Object.entries(translations))
      if (typeof value === "string")
        translations[key] = normalizeTextNewlines(value);
}
/** Mutates only the freshly parsed JSON input; malformed structure still goes to the schema. */
export function normalizeProjectText(value: unknown): void {
  const project = record(value);
  for (const key of ["screens", "symbols"]) {
    const owners = project?.[key];
    if (!Array.isArray(owners)) continue;
    for (const owner of owners) {
      const objects = record(owner)?.objects;
      if (!Array.isArray(objects)) continue;
      for (const object of objects) {
        const shape = record(record(object)?.shape);
        if (shape?.type === "text") normalizeOwner(shape);
        // Symbol 配置の、配置ごとの文言（#345）。
        if (shape?.type === "symbol")
          for (const value of Object.values(record(shape.textValues) ?? {})) {
            const text = record(value);
            if (text) normalizeOwner(text);
          }
        // 面の図形の文字（#305）。種類で分ける（画面切替ボタンの label は文字列で別の型）。
        if (
          shape?.type === "rectangle" ||
          shape?.type === "ellipse" ||
          shape?.type === "polygon"
        ) {
          const label = record(shape.label);
          if (label) normalizeOwner(label);
        }
      }
    }
  }
}
