import {
  alarmLabelViewOf,
  alarmTableName,
  alarmViewApplied,
} from "../alarm-view-state.svelte";
import type { DisplayLocale } from "../localization.svelte";

/**
 * 画面に置く一覧の「出す表」（#480 L5）。種別が分からない間は `table` が無く、部品は
 * すべての警報を出す。仕様: docs/design/graphics/event-list-part.md の「出す表」
 */
export function createAlarmPartTable(options: {
  /** 指定した表の id。無ければすべての警報。 */
  id: () => string | undefined;
  /** 編集画面の見本。表の名前だけを出す。 */
  sample: () => boolean;
  /** 出す言語（null なら原文）と、固定の文の言語。 */
  locale: () => DisplayLocale | null;
  ui: () => DisplayLocale;
  /** 表に分けないときの見出し。 */
  title: () => string;
}) {
  const id = $derived(options.id());
  const tables = $derived(
    id && !options.sample() ? alarmLabelViewOf(options.locale()).tables : [],
  );
  const table = $derived(tables.find((item) => item.id === id) ?? null);
  const unsplit = $derived(!!id && !options.sample() && !table);
  const title = $derived.by((): { text: string; lang: DisplayLocale | "" } => {
    if (table) return { text: table.name, lang: table.lang };
    const sampled = options.sample() && id ? alarmTableName(id) : undefined;
    return { text: sampled || options.title(), lang: options.ui() };
  });
  return {
    get tables() {
      return tables;
    },
    get table() {
      return table;
    },
    /** 表に分けられず、すべての警報を出している。 */
    get unsplit() {
      return unsplit;
    },
    /** 分けていないと知らせる。適用中の定義が分からない間は、出せる警報も無い。 */
    get unsplitNotice() {
      return unsplit && alarmViewApplied();
    },
    /** 見出しが空のときに出す文。 */
    get title() {
      return title;
    },
  };
}
