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

/** 写しの画像が描ける状態になるのを待つ。読めなければ失敗にする。 */
async function loadImage(
  image: HTMLImageElement | SVGImageElement,
): Promise<void> {
  // SVG の image に decode があるのは Chromium 系だけ。ほかは同じ URL を読んで確かめる。
  if ("decode" in image) return (image as HTMLImageElement).decode();
  const probe = new Image();
  probe.src = (image as SVGImageElement).href.baseVal;
  return probe.decode();
}

export interface PrintSheet {
  /** 画像の読込みと、画面の描き直しを待つ。読めない画像があれば写しに断りを入れて false。 */
  ready(): Promise<boolean>;
  /** 印刷の窓を開き、刷り終わる（`afterprint`）か片付けるまで待つ。 */
  print(): Promise<void>;
  discard(): void;
  discarded(): boolean;
}

export function createPrintSheet(
  frame: HTMLElement,
  size: Size,
  title: {
    name: string;
    nameLang: string;
    at: Date;
    locale: string;
    /** 読めない画像があるときに刷る断り。 */
    imageMissing: string;
  },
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
  let finish!: () => void;
  const finished = new Promise<void>((resolve) => (finish = resolve));
  const discard = () => {
    if (discarded) return;
    discarded = true;
    window.removeEventListener("afterprint", discard);
    sheet.remove();
    delete document.documentElement.dataset.printingOperator;
    finish();
  };

  return {
    async ready() {
      const images = [
        ...copy.querySelectorAll<HTMLImageElement | SVGImageElement>(
          "img, image",
        ),
      ];
      let timer: ReturnType<typeof setTimeout> | undefined;
      const complete = await Promise.race([
        Promise.all(images.map(loadImage)).then(
          () => true,
          () => false,
        ),
        new Promise<boolean>((resolve) => {
          timer = setTimeout(() => resolve(false), IMAGE_TIMEOUT_MS);
        }),
      ]);
      clearTimeout(timer);
      if (!complete) {
        // 欠けた図を正常な記録と取り違えないよう、刷る側にも断りを入れる。
        const note = document.createElement("strong");
        note.textContent = title.imageMissing;
        time.before(note);
      }
      await nextPaint();
      return complete;
    },
    async print() {
      // 呼ぶ直前から聞く。前の印刷の遅れた afterprint で、準備中の写しを消さない。
      window.addEventListener("afterprint", discard);
      await window.print();
      // すぐ返る環境では、刷り終わる（または取り消す）まで写しを残す。
      await finished;
    },
    discard,
    discarded: () => discarded,
  };
}
