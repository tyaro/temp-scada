/**
 * 履歴の先頭の行を読み続ける（画面に置く一覧。同じ照会先の部品で 1 つを共有する）。
 * 仕様: docs/design/graphics/event-list-part.md の「更新」
 *
 * - 始めにすぐ読み、変化の知らせ（`signal`）で先頭から読み直す。間隔は `gap` より詰めない。
 * - 待つ間・読む間に来た知らせは捨てず、必ずもう一度読む。知らせが無くても `period` ごとに読む。
 * - 応答が `timeout` の間に来なければ失敗とし、遅れて届いても採らない。
 */
export const EVENT_READ_MS = {
  gap: 5_000,
  period: 30_000,
  timeout: 30_000,
} as const;

/** 応答が無かったことを示す失敗。 */
export class EventReadTimeout extends Error {}

export interface EventReaderState<Row> {
  /** 最後に読めた行（新しい順）。まだ読めていなければ null。 */
  readonly rows: readonly Row[] | null;
  /** 最後に読めた時刻（壁時計）。 */
  readonly okAtMs: number | null;
  /** 直近の読み直しの失敗。読めたら null。 */
  readonly error: unknown;
  /** `rows` が古いかもしれない（失敗した、または長く読めていない）。 */
  readonly stale: boolean;
}

export const EMPTY_EVENT_READ: EventReaderState<never> = {
  rows: null,
  okAtMs: null,
  error: null,
  stale: false,
};

export interface EventReader {
  signal(): void;
  dispose(): void;
}

export function createEventReader<Row>(options: {
  read: () => Promise<readonly Row[]>;
  onchange: (state: EventReaderState<Row>) => void;
  /** この失敗では、持っている行も見せない（権限を失ったなど）。 */
  hides?: (error: unknown) => boolean;
}): EventReader {
  let state: EventReaderState<Row> = EMPTY_EVENT_READ;
  let disposed = false;
  let reading = false;
  let pending = false;
  /** 照会の番号。時間切れの後に届いた応答を捨てる。 */
  let turn = 0;
  // 間隔は、時計の変更に左右されない経過時間で測る。
  let startedAt = 0;
  let okAt: number | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let limit: ReturnType<typeof setTimeout> | undefined;

  const publish = (next: Partial<EventReaderState<Row>>) => {
    state = { ...state, ...next };
    options.onchange(state);
  };
  const schedule = () => {
    clearTimeout(timer);
    const wait = pending ? EVENT_READ_MS.gap : EVENT_READ_MS.period;
    timer = setTimeout(read, Math.max(0, startedAt + wait - performance.now()));
  };
  function read() {
    clearTimeout(timer);
    pending = false;
    reading = true;
    startedAt = performance.now();
    // PC の休止などで長く読めていなければ、読み終わる前から古いと示す。
    if (
      !state.stale &&
      okAt !== null &&
      startedAt - okAt > 2 * EVENT_READ_MS.period
    )
      publish({ stale: true });
    const mine = ++turn;
    const settle = (next: Partial<EventReaderState<Row>>) => {
      if (disposed || mine !== turn) return;
      turn += 1;
      clearTimeout(limit);
      reading = false;
      schedule();
      publish(next);
    };
    const fail = (error: unknown) =>
      settle({
        error,
        stale: true,
        ...(options.hides?.(error) ? { rows: null } : {}),
      });
    limit = setTimeout(
      () => fail(new EventReadTimeout()),
      EVENT_READ_MS.timeout,
    );
    void (async () => options.read())().then((rows) => {
      if (mine === turn) okAt = performance.now();
      settle({ rows, okAtMs: Date.now(), error: null, stale: false });
    }, fail);
  }
  read();
  return {
    signal() {
      if (disposed || pending) return;
      pending = true;
      if (!reading) schedule();
    },
    dispose() {
      disposed = true;
      clearTimeout(timer);
      clearTimeout(limit);
    },
  };
}

/** 新しい出来事の数。`atLeast` は、間に表示していない行がある。 */
export type NewEvents =
  | { readonly kind: "count"; readonly count: number }
  | { readonly kind: "atLeast"; readonly count: number }
  | { readonly kind: "unknown" };

/** 履歴の行を見分けるもの。履歴が作り直されると、同じ通番が別の出来事になる。 */
export interface EventIdentity {
  readonly seq: number;
  readonly atMs: number;
  /** 履歴そのものの id。分からなければ空。違えば別の履歴の出来事。 */
  readonly history: string;
  /** 種類・警報・記録した session など。 */
  readonly key: string;
}

/**
 * 表示中の行（`shown`）の後に増えた出来事。前の先頭が新しい行の中にあれば数えられる。
 * 無いときは、通番と時刻が続いていて `page` 件すべてが後のものなら「`page` 件以上」、
 * それも確かめられなければ（履歴の作り直し・整理など）件数を言わない。
 */
export function newEvents(
  shown: readonly EventIdentity[],
  latest: readonly EventIdentity[],
  page: number,
): NewEvents {
  const head = shown[0];
  if (!head)
    return latest.length < page
      ? { kind: "count", count: latest.length }
      : { kind: "atLeast", count: page };
  const index = latest.findIndex(
    (row) =>
      row.history === head.history &&
      row.seq === head.seq &&
      row.atMs === head.atMs &&
      row.key === head.key,
  );
  if (index >= 0) return { kind: "count", count: index };
  return latest.length >= page &&
    latest.every(
      (row) =>
        row.history === head.history &&
        row.seq > head.seq &&
        row.atMs >= head.atMs,
    )
    ? { kind: "atLeast", count: page }
    : { kind: "unknown" };
}
