import type { Attachment } from "svelte/attachments";
import type { SlotStateLabel } from "./equipment";
import "./state-blink.css";

/**
 * 状態の点滅（#310）。仕様: docs/design/graphics/bool-text-colors.md の「点滅」。
 * 状態の行が `blink: true` のとき、その状態のあいだ文字と追従する図形を点滅させる。
 * `color` があれば「状態の色 ⇄ color」、無ければ「状態の色 ⇄ 薄い状態の色」。
 */
export interface StateBlink {
  /** 2 色の交互の点滅の 2 つめの色（`blinkColor`）。 */
  color?: string;
}

/** 点滅の周期（警報の小札と同じ 1 秒）。前半が点灯、後半が消灯。 */
export const BLINK_PERIOD_MS = 1000;
/** 消灯側の濃さ（警報の小札の `opacity: 0.35` と同じ）。 */
export const BLINK_FADED_ALPHA = 0.35;

export function stateBlinkOf(label: SlotStateLabel): StateBlink | undefined {
  if (!label.blink) return undefined;
  return label.blinkColor === undefined ? {} : { color: label.blinkColor };
}

/** 消灯側の色。2 つめの色が無ければ点灯側の色を薄くする（透明にはしない）。 */
export function blinkOffColor(color: string, blink: StateBlink): string {
  if (blink.color !== undefined) return blink.color;
  const hex = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color);
  if (!hex) return color;
  const [r, g, b] = hex.slice(1).map((part) => parseInt(part, 16));
  return `rgba(${r}, ${g}, ${b}, ${BLINK_FADED_ALPHA})`;
}

/**
 * 端末の中の点滅の位相を揃える。名前に `blink` を含む CSS animation の開始時刻を
 * 文書の時計の原点（0）に置くので、いつ点滅を始めた要素も同じ拍で点灯・消灯する。
 * e2e は `document.getAnimations()` を止めて `currentTime` で点灯側（0）・消灯側
 * （周期の半分）を選ぶ。止めた animation は動かさない。
 */
export function syncBlinkPhase(node: Element): void {
  if (
    typeof node.getAnimations !== "function" ||
    typeof CSSAnimation === "undefined"
  )
    return;
  for (const animation of node.getAnimations())
    if (
      animation instanceof CSSAnimation &&
      animation.animationName.includes("blink") &&
      animation.playState !== "paused"
    )
      animation.startTime = 0;
}

/**
 * 端末で 1 つの拍。点滅の animation が始まるたび（描き始め・状態の変化・編集から
 * プレビューへの切替・動きを減らす設定の解除）に位相を揃える。状態の点滅と、警報の
 * 小札・未確認の下線（`alarm-*-blink`）が同じ時計を使う。
 */
function installBlinkClock() {
  if (typeof document === "undefined") return;
  const key = "__scadaBlinkClock";
  const root = document as unknown as Record<string, boolean>;
  if (root[key]) return;
  root[key] = true;
  document.addEventListener(
    "animationstart",
    (event) => {
      if (
        event.animationName.includes("blink") &&
        event.target instanceof Element
      )
        syncBlinkPhase(event.target);
    },
    true,
  );
}
installBlinkClock();

/**
 * 状態の色を塗る要素（文字・面の塗り・線・表のセル）に付ける。`property` の色を
 * `color` ⇄ 消灯側の色で点滅させる。色が無い・`none`・点滅しない状態では何もしない。
 * 編集モード（`[data-blink-still]` の中）・`prefers-reduced-motion: reduce` では
 * 点滅を止めて枠の印を出し、印刷では点灯側で止める（state-blink.css）。
 */
export function stateBlink(
  property: "fill" | "stroke",
  color: string | undefined,
  blink: StateBlink | undefined,
): Attachment<SVGElement | HTMLElement> {
  return (node) => {
    if (!blink || !color || color === "none") return;
    node.style.setProperty("--scada-blink-off", blinkOffColor(color, blink));
    node.setAttribute("data-state-blink", property);
    syncBlinkPhase(node);
    return () => {
      node.removeAttribute("data-state-blink");
      node.style.removeProperty("--scada-blink-off");
    };
  };
}
