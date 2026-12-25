import { newEvents, type EventIdentity, type NewEvents } from "./event-reader";
import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";

/**
 * 画面に置く履歴の一覧で、先頭より下を見ている間は表を動かさず、見始めたときの行を
 * 持ち続ける。先頭へ戻るか「新しい出来事」を押すと、最新の行に入れ替える。
 * 仕様: docs/design/graphics/event-list-part.md の「更新」。部品の初期化中に呼ぶ。
 */
export function createEventHold<Row>(options: {
  /** 照会先の印。替わったら、持っている行を捨てる。 */
  owner: () => object | undefined;
  latest: () => readonly Row[] | null;
  identity: (row: Row) => EventIdentity;
  /**
   * 新しく読めるたびに、持っている行を直す（送信中 → 結果など）。直した行を持ち続けるので、
   * 最新の頁から外れた後も前の中身へ戻らない。null なら持つのをやめる。変わらなければ
   * 同じ配列を返す。
   */
  renew?: (held: readonly Row[]) => readonly Row[] | null;
  /** 1 回に読む件数。 */
  page: number;
  /** 新しい出来事の数え方。省けば `newEvents`。 */
  count?: typeof newEvents;
  scroller: () => HTMLDivElement | undefined;
  locale: () => DisplayLocale;
}) {
  let held = $state.raw<{ owner: object; rows: readonly Row[] } | null>(null);
  const latest = $derived(options.latest());
  /** 照会先か履歴そのものが替わった行は、持ち続けない。 */
  const current = (kept: typeof held) =>
    kept !== null &&
    latest !== null &&
    kept.owner === options.owner() &&
    // 空になったら、作り直された履歴かもしれない（空の応答は履歴の id を持たない）。
    latest.length > 0 &&
    kept.rows.length > 0 &&
    options.identity(latest[0]).history ===
      options.identity(kept.rows[0]).history;
  // 権限を失って行を消した後に読めるようになっても、前の行を戻さない。
  $effect.pre(() => {
    if (held && !current(held)) held = null;
  });
  $effect.pre(() => {
    if (!held || !latest || !options.renew) return;
    const renewed = options.renew(held.rows);
    if (renewed !== held.rows)
      held = renewed?.length ? { owner: held.owner, rows: renewed } : null;
  });
  const rows = $derived(held && current(held) ? held.rows : latest);
  const fresh = $derived<NewEvents | null>(
    latest && rows && rows !== latest
      ? (options.count ?? newEvents)(
          rows.map(options.identity),
          latest.map(options.identity),
          options.page,
        )
      : null,
  );
  const freshText = $derived.by(() => {
    const locale = options.locale();
    if (!fresh || (fresh.kind === "count" && !fresh.count)) return "";
    if (fresh.kind === "count")
      return m.event_list_new({ count: fresh.count }, { locale });
    return fresh.kind === "atLeast"
      ? m.event_list_new_at_least({ count: fresh.count }, { locale })
      : m.event_list_new_unknown({}, { locale });
  });
  return {
    /** 表に出す行。まだ読めていなければ null。 */
    get rows() {
      return rows;
    },
    /** 「新しい出来事 n 件」。無ければ空。 */
    get freshText() {
      return freshText;
    },
    scrolled() {
      const scroller = options.scroller();
      const owner = options.owner();
      if (!scroller || !owner) return;
      if (scroller.scrollTop <= 0) held = null;
      else if (rows && (!held || held.owner !== owner)) held = { owner, rows };
    },
    showLatest(event: MouseEvent) {
      event.stopPropagation();
      held = null;
      const scroller = options.scroller();
      if (!scroller) return;
      scroller.scrollTop = 0;
      scroller.focus({ preventScroll: true });
    },
  };
}
