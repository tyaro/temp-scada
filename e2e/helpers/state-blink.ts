import type { Page } from "@playwright/test";

/**
 * 点滅を止め、拍の位置を選ぶ。`0` は点灯側、周期の半分（`500`）は消灯側。
 * 点滅中の色を `expect.poll` で待つと、読み直しの間隔（1 秒）が点滅の周期（1 秒）と
 * 揃って片側だけを読み続けることがあるので、色はこれで止めてから読む。
 * 点滅が始まってから（`data-state-blink` が付いてから）呼ぶ。
 */
export const holdBeat = (page: Page, at: number) =>
  page.evaluate((at) => {
    for (const animation of document.getAnimations())
      if (
        animation instanceof CSSAnimation &&
        animation.animationName.includes("blink")
      ) {
        animation.pause();
        animation.currentTime = at;
      }
  }, at);
