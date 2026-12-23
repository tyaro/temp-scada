import "./print-sheet.css";
import { formatClock } from "../clock-format";
import type { Size } from "./operator-layout";

/**
 * 運転表示の印刷の写し（#314）。仕様: docs/design/graphics/operator-print.md
 * 表示中の枠と主画面の DOM を写すので、値・時計・トレンドは写した時点で止まる。
 */

/** 用紙（A4 横、余白 10mm）の中で、見出しの下に画面を置ける大きさ（mm）。 */
export const PRINT_AREA: Size = { width: 277, height: 180 };
const PX_PER_MM = 96 / 25.4;
/** 画像の読込みを待つ上限。読めない画像があっても印刷は止めない。 */
const IMAGE_TIMEOUT_MS = 3000;

/** 画面の画素から用紙への倍率と、左右の中央に置く位置（mm）。 */
export function printPlacement(
  frame: Size,
  area: Size = PRINT_AREA,
): { scale: number; left: number } {
  const scale = Math.min(
    (area.width * PX_PER_MM) / frame.width,
    (area.height * PX_PER_MM) / frame.height,
  );
  return {
    scale,
    left: (area.width - (frame.width * scale) / PX_PER_MM) / 2,
  };
}

const REFERENCE_ATTRIBUTES = [
  "href",
  "xlink:href",
  "for",
  "aria-labelledby",
  "aria-describedby",
];

/**
 * 写しの id を付け替え、同じ写しの中の参照（`url(#…)`・`href="#…"`・id の並び）を合わせる。
 * 印刷では元の画面を消すので、元の側の模様・切り抜きを指したままだと描かれない。
 */
export function renameIds(root: Element, prefix: string): void {
  const elements = [root, ...root.querySelectorAll("*")];
  const ids = new Set(elements.map((e) => e.id).filter(Boolean));
  if (!ids.size) return;
  for (const element of elements)
    for (const attribute of [...element.attributes]) {
      const { name, value } = attribute;
      let next = value;
      if (name === "id") next = value ? prefix + value : value;
      else if (REFERENCE_ATTRIBUTES.includes(name))
        next = value.startsWith("#")
          ? ids.has(value.slice(1))
            ? `#${prefix}${value.slice(1)}`
            : value
          : name.endsWith("href")
            ? value
            : value
                .split(/\s+/)
                .map((id) => (ids.has(id) ? prefix + id : id))
                .join(" ");
      else if (value.includes("url("))
        next = value.replace(
          /url\((["']?)#([^"')]+)\1\)/g,
          (whole, quote: string, id: string) =>
            ids.has(id) ? `url(${quote}#${prefix}${id}${quote})` : whole,
        );
      if (next !== value) attribute.value = next;
    }
}

const nextPaint = () =>
  new Promise<void>((resolve) => {
    // 裏のタブでは描画の知らせが来ないので、時間でも進める。
    const timer = setTimeout(resolve, 200);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        clearTimeout(timer);
        resolve();
      }),
    );
  });

export interface PrintSheet {
  /** 画像の読込みと、画面の描き直しを待つ。 */
  ready(): Promise<void>;
  discard(): void;
  discarded(): boolean;
}

export function createPrintSheet(
  frame: HTMLElement,
  size: Size,
  title: { name: string; nameLang: string; at: Date; locale: string },
): PrintSheet {
  const sheet = document.createElement("section");
  sheet.dataset.printSheet = "";
  sheet.lang = title.locale;
  sheet.inert = true;

  const heading = document.createElement("header");
  const name = document.createElement("span");
  name.lang = title.nameLang;
  name.textContent = title.name;
  const time = document.createElement("time");
  time.dateTime = title.at.toISOString();
  time.textContent = formatClock(
    { format: "dateTime", seconds: true },
    title.at,
  );
  heading.append(name, time);

  const copy = frame.cloneNode(true) as HTMLElement;
  copy.removeAttribute("data-testid");
  copy.dataset.printFrame = "";
  // 図形の文字の言語は、写す元の祖先から受けている。
  copy.lang = frame.closest<HTMLElement>("[lang]")?.lang ?? "";
  renameIds(copy, "print-");
  const { scale, left } = printPlacement(size);
  copy.setAttribute(
    "style",
    `left:${left}mm;width:${size.width}px;height:${size.height}px;transform:scale(${scale})`,
  );
  sheet.append(heading, copy);
  document.body.append(sheet);
  document.documentElement.dataset.printingOperator = "";

  let discarded = false;
  const discard = () => {
    if (discarded) return;
    discarded = true;
    window.removeEventListener("afterprint", discard);
    sheet.remove();
    delete document.documentElement.dataset.printingOperator;
  };
  // 印刷の窓をすぐ返す環境でも刷り終わるまで残すため、片付けは afterprint で行う。
  window.addEventListener("afterprint", discard);

  return {
    async ready() {
      const images = [
        ...copy.querySelectorAll<HTMLImageElement | SVGImageElement>(
          "img, image",
        ),
      ].map((image) =>
        "decode" in image
          ? (image as HTMLImageElement).decode().catch(() => {})
          : undefined,
      );
      let timer: ReturnType<typeof setTimeout> | undefined;
      await Promise.race([
        Promise.all(images),
        new Promise((resolve) => {
          timer = setTimeout(resolve, IMAGE_TIMEOUT_MS);
        }),
      ]);
      clearTimeout(timer);
      await nextPaint();
    },
    discard,
    discarded: () => discarded,
  };
}
