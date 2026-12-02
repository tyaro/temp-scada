/**
 * The theme's chart colours (`--banto-chart-1..8`) as computed RGB, kept in
 * step with theme changes. The trend part takes colour slots only for its
 * theme handling, so a definition colour is mapped to the nearest slot
 * (`nearestColorSlots`; a bridge until banto-industrial#1272). Shared by the
 * history workspace's chart and the always-on trend (#359 L4c): one observer
 * for the whole document while any chart is mounted.
 */
import type { Rgb } from "./trend-adapter";

let palette = $state.raw<(Rgb | null)[]>([]);
let users = 0;
let observer: MutationObserver | null = null;

function readPalette() {
  const probe = document.createElement("span");
  probe.style.display = "none";
  document.body.append(probe);
  palette = Array.from({ length: 8 }, (_, index) => {
    probe.style.color = `var(--banto-chart-${index + 1})`;
    const match = /^rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(
      getComputedStyle(probe).color,
    );
    return match
      ? ([Number(match[1]), Number(match[2]), Number(match[3])] as const)
      : null;
  });
  probe.remove();
}

/** Start following the theme (call from `onMount`); returns the release. */
export function watchChartPalette(): () => void {
  if (users++ === 0) {
    readPalette();
    observer = new MutationObserver(readPalette);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme", "class", "style"],
    });
  }
  return () => {
    if (--users === 0) {
      observer?.disconnect();
      observer = null;
    }
  };
}

/** The current palette (reactive). */
export function chartPalette(): readonly (Rgb | null)[] {
  return palette;
}
