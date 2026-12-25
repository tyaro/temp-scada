import { EVENT_LIST_SOURCES } from "./event-list";
import type { ScreenObject, SymbolDefinition } from "./project";

/** Display labels never participate in reference resolution or object identity. */
export function placementLabel(
  object: ScreenObject,
  definitions: SymbolDefinition[] = [],
): string {
  if (object.name) return object.name;
  const kind =
    object.shape.type === "symbol"
      ? (definitions.find(
          (definition) =>
            object.shape.type === "symbol" &&
            definition.id === object.shape.symbolId,
        )?.name ?? "Symbol")
      : object.shape.type === "screenView"
        ? "埋込画面"
        : object.shape.type === "trend"
          ? "トレンド"
          : object.shape.type === "level"
            ? "液位"
            : object.shape.type === "table"
              ? "表"
              : object.shape.type === "clock"
                ? "時計"
                : object.shape.type === "switch"
                  ? "切替スイッチ"
                  : object.shape.type === "navButton"
                    ? "画面切替"
                    : object.shape.type === "pageList"
                      ? "画面の一覧"
                      : object.shape.type === "alarmBadge"
                        ? "警報の小札"
                        : object.shape.type === "alarmBanner"
                          ? "警報の帯"
                          : object.shape.type === "eventList"
                            ? EVENT_LIST_SOURCES[object.shape.source].title
                            : object.shape.type;
  return `${kind} · ${object.order}`;
}
