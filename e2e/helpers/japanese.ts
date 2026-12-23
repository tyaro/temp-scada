import type { Locator } from "@playwright/test";

/**
 * その中で日本語のまま英語と示している文（文字・aria-label・title）。`lang="ja"` の
 * 部分（原文の警報名など）と、`lang=""`（言語の分からない名前）は数えない。
 * 英語表示の抜けを見つけるのに使う。
 */
export const japaneseIn = (root: Locator): Promise<string[]> =>
  root.evaluate((element) => {
    const japanese = /[ぁ-んァ-ヶ一-龠（）「」・／、。〜]/;
    const found: string[] = [];
    const add = (at: Element, text: string | null) => {
      if (
        text &&
        japanese.test(text) &&
        !["ja", ""].includes(
          at.closest("[lang]")?.getAttribute("lang") ?? "none",
        )
      )
        found.push(text.trim());
    };
    for (const at of [element, ...element.querySelectorAll("*")]) {
      for (const name of ["aria-label", "title", "placeholder"])
        add(at, at.getAttribute(name));
      for (const node of at.childNodes)
        if (node.nodeType === Node.TEXT_NODE) add(at, node.textContent);
    }
    return found;
  });
