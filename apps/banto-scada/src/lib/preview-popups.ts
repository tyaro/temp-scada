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
  /** 入力の小窓を開いた要素（中身の高さが変わったら位置を決め直す）。 */
  readonly anchor?: PopupAnchor;
}
/**
 * `tuning`: 機器のチューニングの窓（instrument-faceplate §3・§4、#311 F5a）。
 * `write`: 画面の要素を押して開く入力の小窓（screen-write-entry §5.1、#312 W1b）。
 */
export type PopupKind = "screen" | "equipment" | "tuning" | "write";
/** 入力の小窓の既定の高さ（開いた後に中身へ縮める）。 */
export const WRITE_POPUP_HEIGHT = 360;
/** 押した要素の矩形（小窓の表示領域の座標）。 */
export interface PopupAnchor {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}
/**
 * 押した要素の近くの位置。下に収まれば要素の下、収まらず上に収まれば上、
 * どちらも無理なら下に置いて領域へ収める（`popupFrame`）。
 */
export function anchoredPosition(
  anchor: PopupAnchor,
  size: PopupArea,
  area: PopupArea,
): { x: number; y: number } {
  const gap = 6;
  const below = anchor.y + anchor.height + gap;
  const above = anchor.y - gap - size.height;
  return {
    x: anchor.x,
    y: below + size.height <= area.height || above < 0 ? below : above,
  };
}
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
  anchor?: PopupAnchor,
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
  const size = writeSize(area);
  const at =
    kind === "write" && anchor
      ? anchoredPosition(anchor, size, area)
      : { x: 24 + windows.length * 24, y: 24 + windows.length * 24 };
  const frame = popupFrame(
    {
      ...at,
      // 機器の小窓は細長い 1 列の盤面（instrument-faceplate §1、#311 F4b）。
      // チューニングの窓は大きく、表示域の 9 割まで（§4）。
      width:
        kind === "equipment" || kind === "write"
          ? EQUIPMENT_POPUP_WIDTH
          : kind === "tuning"
            ? Math.min(TUNING_POPUP_SIZE.width, area.width * 0.9)
            : Math.min(720, area.width * 0.8),
      // 機器の小窓は開いた後に PreviewWindow が中身の高さへ縮める。
      height:
        kind === "write"
          ? size.height
          : kind === "equipment"
            ? equipmentPopupMaxHeight(area)
            : kind === "tuning"
              ? Math.min(TUNING_POPUP_SIZE.height, area.height * 0.9)
              : Math.min(480, area.height * 0.8),
    },
    area,
  );
  return [
    ...windows,
    {
      targetId,
      kind,
      cost,
      frame,
      ...(kind === "write" && anchor ? { anchor } : {}),
    },
  ];
}
/** 入力の小窓の既定の寸法。 */
function writeSize(area: PopupArea): PopupArea {
  return {
    width: EQUIPMENT_POPUP_WIDTH,
    height: Math.min(WRITE_POPUP_HEIGHT, area.height * 0.9),
  };
}
/**
 * 開いている入力の小窓を、別の要素から押し直したときにその近くへ移す
 * （寸法はそのまま）。
 */
export function anchorPopup(
  windows: PreviewPopups,
  targetId: string,
  anchor: PopupAnchor,
  area: PopupArea,
): PreviewPopups {
  const entry = windows.find(
    (w) => w.targetId === targetId && w.kind === "write",
  );
  if (!entry) throw new Error("小窓が見つかりません。");
  return positionPopup(
    windows,
    targetId,
    { ...entry.frame, ...anchoredPosition(anchor, entry.frame, area) },
    area,
    "write",
  ).map((w) =>
    w.targetId === targetId && w.kind === "write" ? { ...w, anchor } : w,
  );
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
