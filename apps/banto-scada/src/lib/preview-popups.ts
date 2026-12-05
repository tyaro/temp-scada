/** Transient preview windows. Never serialized into Project, history or browser settings. */
export const MAX_PREVIEW_POPUPS = 4;
export const MAX_POPUP_PLACEMENTS = 20_000;
/** Default width of an equipment popup: the narrowest a popup may be. */
export const EQUIPMENT_POPUP_WIDTH = 320;
/** The equipment popup's height before it fits its faceplate, and its cap. */
export function equipmentPopupMaxHeight(area: { height: number }) {
  return Math.min(720, area.height * 0.9);
}
/** チューニングの窓の既定の寸法（表示域の 9 割まで）。 */
export const TUNING_POPUP_SIZE = { width: 1240, height: 600 } as const;
export interface PopupArea {
  readonly width: number;
  readonly height: number;
}
export interface PopupFrame extends PopupArea {
  readonly x: number;
  readonly y: number;
}
export interface PreviewPopup {
  readonly targetId: string;
  readonly kind: PopupKind;
  readonly cost: number;
  readonly frame: PopupFrame;
}
/** `tuning`: 機器のチューニングの窓（instrument-faceplate §3・§4、#311 F5a）。 */
export type PopupKind = "screen" | "equipment" | "tuning";
export const popupKey = (entry: Pick<PreviewPopup, "kind" | "targetId">) =>
  `${entry.kind}:${entry.targetId}`;
/** Bottom to top. Identity is kind + target within the current Project generation. */
export type PreviewPopups = readonly PreviewPopup[];
function finite(value: number) {
  if (!Number.isFinite(value))
    throw new Error("小窓の位置・寸法は有限の数値にしてください。");
  return value;
}
export function popupFrame(frame: PopupFrame, area: PopupArea): PopupFrame {
  const available = {
    width: Math.max(0, finite(area.width)),
    height: Math.max(0, finite(area.height)),
  };
  const width = Math.min(
    available.width,
    Math.max(Math.min(320, available.width), finite(frame.width)),
  );
  const height = Math.min(
    available.height,
    Math.max(Math.min(220, available.height), finite(frame.height)),
  );
  return {
    x: Math.max(0, Math.min(finite(frame.x), available.width - width)),
    y: Math.max(0, Math.min(finite(frame.y), available.height - height)),
    width,
    height,
  };
}
export function frontPopup(
  windows: PreviewPopups,
  targetId: string,
  kind: PopupKind = "screen",
): PreviewPopups {
  const entry = windows.find((w) => w.targetId === targetId && w.kind === kind);
  if (!entry) throw new Error("小窓が見つかりません。");
  return windows.at(-1) === entry
    ? windows
    : [...windows.filter((w) => w !== entry), entry];
}
export function openPopup(
  windows: PreviewPopups,
  targetId: string,
  cost: number,
  area: PopupArea,
  kind: PopupKind = "screen",
): PreviewPopups {
  if (windows.some((w) => w.targetId === targetId && w.kind === kind))
    return frontPopup(windows, targetId, kind);
  if (!targetId || !Number.isSafeInteger(cost) || cost < 0)
    throw new Error("小窓の画面または描画配置数が不正です。");
  if (windows.length >= MAX_PREVIEW_POPUPS)
    throw new Error(
      "表示確認の小窓は4件までです。不要な小窓を閉じてください。",
    );
  if (windows.reduce((sum, w) => sum + w.cost, 0) + cost > MAX_POPUP_PLACEMENTS)
    throw new Error(
      "小窓全体の描画配置数は20,000件以下にしてください。不要な小窓を閉じるか、参照元の配置を減らしてください。",
    );
  if (area.width <= 0 || area.height <= 0)
    throw new Error("小窓を表示する領域がありません。");
  const frame = popupFrame(
    {
      x: 24 + windows.length * 24,
      y: 24 + windows.length * 24,
      // 機器の小窓は細長い 1 列の盤面（instrument-faceplate §1、#311 F4b）。
      // チューニングの窓は大きく、表示域の 9 割まで（§4）。
      width:
        kind === "equipment"
          ? EQUIPMENT_POPUP_WIDTH
          : kind === "tuning"
            ? Math.min(TUNING_POPUP_SIZE.width, area.width * 0.9)
            : Math.min(720, area.width * 0.8),
      // 機器の小窓は開いた後に PreviewWindow が中身の高さへ縮める。
      height:
        kind === "equipment"
          ? equipmentPopupMaxHeight(area)
          : kind === "tuning"
            ? Math.min(TUNING_POPUP_SIZE.height, area.height * 0.9)
            : Math.min(480, area.height * 0.8),
    },
    area,
  );
  return [...windows, { targetId, kind, cost, frame }];
}
export function positionPopup(
  windows: PreviewPopups,
  targetId: string,
  frame: PopupFrame,
  area: PopupArea,
  kind: PopupKind = "screen",
): PreviewPopups {
  if (!windows.some((w) => w.targetId === targetId && w.kind === kind))
    throw new Error("小窓が見つかりません。");
  const next = popupFrame(frame, area);
  return windows.map((w) =>
    w.targetId === targetId && w.kind === kind ? { ...w, frame: next } : w,
  );
}
export function constrainPopups(
  windows: PreviewPopups,
  area: PopupArea,
): PreviewPopups {
  return windows.map((w) => ({ ...w, frame: popupFrame(w.frame, area) }));
}
export function closePopup(
  windows: PreviewPopups,
  targetId: string,
  kind: PopupKind = "screen",
): PreviewPopups {
  return windows.filter((w) => !(w.targetId === targetId && w.kind === kind));
}
