import { untrack } from "svelte";
import {
  ALARM_HISTORY_PAGE,
  alarmHistoryQuery,
  type AlarmHistoryIssue,
  type AlarmHistoryReplaced,
} from "../alarm-list";
import type { AlarmSnapshot } from "../alarm-mirror";
import type { AlarmLabelChoice, AlarmTableTab } from "../alarm-tables";
import type { DisplayLocale } from "../localization.svelte";
import type { AlarmEventRead, AlarmFeed } from "../project-file-service";
import { alarmReasonOf } from "./alarm-ack.svelte";
import type { AlarmHistoryRead } from "./alarm-history-source.svelte";
import {
  eventsAfter,
  followsHistory,
  matchesHistory,
  type AlarmHistoryTail,
} from "./alarm-history-tail";

/** 開いたまま持つ行の数。超えた古い行は捨て、「続きを読む」で読み直す。 */
const ROWS_KEPT = 2_000;
/** 切れていた間を埋めるときに読む頁の数。足りなければ前の行を捨てる。 */
const REJOIN_PAGES = 5;
/** 埋めるのに失敗したとき、次に試すまでの時間。 */
const RETRY_MS = 30_000;

type Filters = {
  from: string;
  to: string;
  kind: string;
  /** 種別と区分。 */
  labels: AlarmLabelChoice;
};

/**
 * アラーム一覧の窓の「履歴」の照会と行。部品の初期化中に呼ぶ（`$effect` を持つ）。
 *
 * - 履歴の口で読み、写しが履歴の位置を持つ版では、開いている間に届いた出来事を先頭に足す。
 *   古い版と暫定 Engine では、照会を押したときだけ読む。
 * - 切断などで間が欠けたら、欠けた分を履歴の口で読んでつなぐ。
 *
 * 仕様: docs/design/runtime/alarm-labels.md §6.3
 */
export function createAlarmHistoryWindow(options: {
  open: () => boolean;
  /** 「履歴」のタブを見せている。 */
  shown: () => boolean;
  feed: () => AlarmFeed | undefined;
  snapshot: () => AlarmSnapshot | null;
  viewer: () => string;
  /** 配信で届いた続き。履歴の位置の無い版では null。 */
  tail: () => AlarmHistoryTail | null;
  /** 変化を受け取れていて、写しが追いついている。 */
  synced: () => boolean;
  /** 見せている起きた順の表。「履歴」なら null。替われば読み直す。 */
  table?: () => AlarmTableTab | null;
  /** 今の写しで絞れる項目のキー。欄の消えた項目の条件は外す。 */
  labelKeys?: () => readonly string[];
  /** 警報名の言語。別の Project の行は、原文の言語が分からない（空）。 */
  originalLangOf: (projectId: string | null | undefined) => DisplayLocale | "";
}) {
  const filters = $state<Filters>({
    from: "",
    to: "",
    kind: "",
    labels: {},
  });
  /** 取った行（新しい順）と、そのときの今の適用（言語が替わっても文を作り直せるように持つ）。 */
  let rows = $state.raw<readonly AlarmHistoryRead[]>([]);
  let more = $state(false);
  let busy = $state(false);
  let issue = $state.raw<AlarmHistoryIssue | null>(null);
  /** 警報サーバーの履歴が作り直された（§5.3）。先頭から読み直せたら `reread`。次に
   * 利用者が照会するか照会先が変わるまで残す。 */
  let replaced = $state<AlarmHistoryReplaced>(null);
  let loaded = $state(false);
  /** 表示中の行を取った照会の条件。「続きを読む」と続きの追加はこれを使う。 */
  let submitted = $state.raw<Filters | null>(null);
  /** 最後に始めた照会の条件（応答を待つ間も、使えない条件を見つけるために持つ）。 */
  let asked = $state.raw<Filters | null>(null);
  /** 表示中の照会の印。照会し直すたびに替わる（保持している行を捨てる）。 */
  let listing = $state.raw({});
  /** `rows` に入れ終えた履歴の位置（絞り込む前の通番）。無ければ続きを足さない。 */
  let seen = $state.raw<{ id: string; seq: number } | null>(null);
  /** 位置から読めなかった履歴。同じ id では試し直さない。 */
  let refused: string | null = null;
  /**
   * 履歴が作り直されて行を捨てた後の、読み直す条件。読めるまで持ち、失敗しても時間を
   * 置いて試し直す（`loaded` は下りているので、それでは見分けられない）。
   */
  let reload = $state.raw<Filters | null>(null);
  /** 自動の取り直し（間を埋めるのを含む）に失敗した。時間を置いて試し直す。 */
  let rejoinFailed = $state(false);

  const current = $derived(
    options.synced() && options.snapshot()?.server?.current !== false,
  );
  const live = $derived(current ? options.tail() : null);
  // 位置の無い古い版へ切り戻された。足すのをやめ、照会を押したときだけ読む。
  $effect(() => {
    if (current && !options.tail()) seen = null;
  });

  /**
   * 表示中の履歴の照会先（feed と監視中の Project）。host は監視中の Project の DB を
   * 照会するので、照会先が変われば行・カーソルを捨て、古い照会の応答も採らない。
   */
  // 同じ Project を開き直しても閉じていた間の警報を先頭から取り直す。
  // 閉じる前の照会が遅れて戻っても次の窓に行・カーソルを渡さない。
  let opening = $state.raw(Symbol());
  $effect(() => {
    if (!options.open()) {
      opening = Symbol();
      issue = null;
      // 種別と区分の絞り込みは、開くたびに解く。
      filters.labels = {};
    }
  });
  // 同じ Project でも接続先・Hub が替われば別の照会。通常の配信では
  // 同じ値を保ち、A → B → A と戻っても最初の A の応答は受け取らない。
  const feed = $derived(options.feed());
  const viewer = $derived(options.viewer());
  const projectId = $derived(options.snapshot()?.monitored?.projectId ?? null);
  const hubId = $derived(options.snapshot()?.server?.hubId ?? null);
  const connectionId = $derived(
    options.snapshot()?.server?.connectionId ?? null,
  );
  // 写しのたびに作り直されるので、中身が同じ間は同じ表とみなす。
  // 名前（言語の切替でも変わる）は照会に関わらない。
  const tableKey = $derived.by(() => {
    const shown = options.table?.();
    return JSON.stringify(shown ? { ...shown, name: "", lang: "" } : null);
  });
  const table = $derived(JSON.parse(tableKey) as AlarmTableTab | null);
  // 古い版へ戻るか項目が消えると、欄も消えて条件を解けなくなる。その項目の条件を外し、
  // 使った行・カーソル・遅れて届く応答も捨てて取り直す。同期が済むまでは決めない。
  let unfiltered = $state.raw(Symbol());
  const allowed = $derived(new Set(options.labelKeys?.() ?? []));
  const usable = (labels: AlarmLabelChoice): AlarmLabelChoice =>
    Object.fromEntries(
      Object.entries(labels).filter(([key]) => allowed.has(key)),
    );
  $effect.pre(() => {
    if (!current) return;
    const stale = (used: Filters | null) =>
      !!used && Object.keys(used.labels).some((key) => !allowed.has(key));
    if (stale(filters)) filters.labels = usable(filters.labels);
    if (![submitted, asked, reload].some(stale)) return;
    submitted = asked = reload = null;
    unfiltered = Symbol();
  });
  const target = $derived({
    opening,
    unfiltered,
    table,
    feed,
    viewer,
    projectId,
    hubId,
    connectionId,
  });
  type Target = typeof target;
  let owner: Target | null = null;
  // 照会先が変わったら表示中の行・カーソルを捨てる（取り直しは下の effect）。
  $effect(() => {
    const next = target;
    if (owner === next) return;
    issue = null;
    drop();
    reload = null;
    submitted = null;
    owner = null;
    replaced = null;
    refused = null;
  });
  function drop() {
    rows = [];
    more = false;
    loaded = false;
    seen = null;
    rejoinFailed = false;
  }

  /** 自動で照会した照会先。照会先ごとに 1 回だけ自動で照会する（失敗で繰り返さない）。 */
  let autoTarget: Target | null = null;
  // 「履歴」タブを開いていて、まだ行の無い照会先なら照会する。前の照会先の照会が
  // 終わるのを待ってから始める（busy が下りると再評価される）。窓を閉じて
  // いる間に照会先が変わった場合も、履歴タブのまま開き直したときに照会する。
  $effect(() => {
    const next = target;
    if (!options.open() || !options.shown() || loaded || busy) return;
    if (autoTarget === next) return;
    autoTarget = next;
    untrack(() => void load(false));
  });

  /** 行に、読んだときの今の適用と言語を添える。 */
  function readsOf(
    reads: readonly AlarmEventRead[],
    from: Target,
  ): AlarmHistoryRead[] {
    // scada-server の行は、今の適用と同じ Project の行だけ今の名前で引く（§5.3）。
    const applied = options.snapshot()?.applied;
    const context = {
      projectId: applied?.projectId ?? null,
      displays: applied?.displays,
    };
    return reads.map((read) => ({
      read,
      context,
      // この端末の Engine の行は、監視中の Project の記録から読んだもの。
      lang: options.originalLangOf(
        read.projectId === undefined ? from.projectId : read.projectId,
      ),
    }));
  }

  async function load(next: boolean, again: Filters | null = null) {
    if (!feed?.history || busy) return;
    const last = next ? rows.at(-1)?.read : undefined;
    // 続きと取り直しは最後に照会した条件で取る（入力欄を変えただけでは別の照会と混ぜない）。
    const used =
      again ??
      (next && submitted
        ? submitted
        : { ...filters, labels: usable(filters.labels) });
    const built = alarmHistoryQuery(
      used,
      last?.seq ?? null,
      last?.historyId,
      table,
    );
    if ("issue" in built) {
      issue = built.issue;
      return;
    }
    // 続きは同じ照会先でだけ取る（ほかの Project の DB へカーソルを送らない）。
    const from = target;
    if (next && owner !== from) return;
    // 写しの位置までを読み、その後は届いた出来事を足す。
    const at =
      !next && live && live.id !== refused && followsHistory(built.query)
        ? { id: live.id, seq: live.seq }
        : null;
    const query = at
      ? { ...built.query, beforeSeq: at.seq + 1, historyId: at.id }
      : built.query;
    busy = true;
    asked = used;
    issue = null;
    // 利用者の照会・続きでは案内を下ろす（取り直しの照会では残す）。
    if (!again) {
      replaced = null;
      reload = null;
    }
    let restart = false;
    try {
      const answer = await feed.history(query);
      // 照会の間に照会先が変わったら、応答は採らない（新しい照会先で取り直す）。
      if (from !== target) return;
      // 照会先が変わる前に取った行の続きは、捨てた行には足さない。
      if (next && owner !== from) return;
      const reads = readsOf(answer, from);
      if (again && replaced === "reading") replaced = "reread";
      if (next) rows = [...rows, ...reads];
      else {
        rows = reads;
        seen = at;
        listing = {};
        rejoinFailed = false;
        reload = null;
      }
      submitted = used;
      owner = from;
      more = answer.length >= ALARM_HISTORY_PAGE;
      loaded = true;
    } catch (error) {
      if (from !== target) return;
      if (isReplaced(error) && next) {
        // 履歴が作り直された。古い行に続きをつながず、先頭から取り直す。
        drop();
        reload = used;
        restart = true;
        replaced = "reading";
      } else if (isReplaced(error) && at) {
        // 写しがまだ前の履歴のもの。位置を使わずに読み、写しが替わったら読み直す。
        refused = at.id;
        restart = true;
      } else {
        issue = { failed: alarmReasonOf(error) };
        // 自動の取り直しは、時間を置いてから試し直す。
        if (again) rejoinFailed = true;
      }
    } finally {
      busy = false;
    }
    if (restart) await load(false, used);
  }

  $effect(() => {
    const used = reload;
    if (!options.open() || !used || busy || rejoinFailed) return;
    untrack(() => void load(false, used));
  });

  // 届いた出来事を先頭に足す。間が欠けていれば、履歴の口で埋める。
  $effect(() => {
    const tail = live;
    if (!options.open() || !loaded || busy || !tail || !submitted) return;
    const built = alarmHistoryQuery(submitted, null, undefined, table);
    if ("issue" in built || !followsHistory(built.query)) return;
    const at = seen;
    if (!at) {
      // 開いたときは写しが追いついていなかった。位置から読み直す。
      if (tail.id !== refused && !rejoinFailed)
        untrack(() => void load(false, submitted));
      return;
    }
    if (at.id !== tail.id) {
      untrack(() => {
        replaced = "reading";
        reload = submitted;
        drop();
        void load(false, reload);
      });
      return;
    }
    if (at.seq === tail.seq) return;
    const events = eventsAfter(tail, at.seq);
    if (!events) {
      if (!rejoinFailed) untrack(() => void rejoin(tail, at.seq));
      return;
    }
    untrack(() => {
      rejoinFailed = false;
      const added = events.filter((e) => matchesHistory(e, built.query));
      add(readsOf(added.reverse(), target));
      seen = { id: tail.id, seq: tail.seq };
    });
  });
  $effect(() => {
    if (!rejoinFailed) return;
    const timer = setTimeout(() => (rejoinFailed = false), RETRY_MS);
    return () => clearTimeout(timer);
  });

  /**
   * 足し続けている表が、今は最新でない理由。`stopped` は切断・再同期中と、間を埋めるのに
   * 失敗して待っている間。`filling` は、つながった後に欠けた間を読んでいる（つなぎ終える
   * まで出す）。
   */
  const progress = $derived.by((): "stopped" | "filling" | null => {
    if (!loaded || !seen) return null;
    if (!live || rejoinFailed) return "stopped";
    return live.id !== seen.id || !eventsAfter(live, seen.seq)
      ? "filling"
      : null;
  });

  function add(newer: readonly AlarmHistoryRead[]) {
    if (!newer.length) return;
    // 自分で「続きを読む」を重ねた行は、数を増やさないだけで減らさない。
    const kept = Math.max(ROWS_KEPT, rows.length);
    const all = [...newer, ...rows];
    if (all.length > kept) more = true;
    rows = all.slice(0, kept);
  }

  /** 通番 `after` の後から `tail` の位置までを読み、表の先頭につなぐ。 */
  async function rejoin(tail: AlarmHistoryTail, after: number) {
    const from = target;
    const shown = listing;
    const built =
      submitted && alarmHistoryQuery(submitted, null, undefined, table);
    if (!feed?.history || !built || "issue" in built) return;
    busy = true;
    try {
      const newer: AlarmEventRead[] = [];
      let joined = false;
      for (let page = 0; page < REJOIN_PAGES && !joined; page += 1) {
        const answer: AlarmEventRead[] = await feed.history({
          ...built.query,
          beforeSeq: newer.at(-1)?.seq ?? tail.seq + 1,
          historyId: tail.id,
        });
        if (from !== target || shown !== listing) return;
        const fresh = answer.filter((read) => read.seq > after);
        newer.push(...fresh);
        joined =
          fresh.length < answer.length || answer.length < ALARM_HISTORY_PAGE;
      }
      const reads = readsOf(newer, from);
      if (joined) add(reads);
      else {
        // 読み切れない。間の空いた表にせず、続きは「続きを読む」でたどる。
        // 下を見ていて持ち続けている行も、続きがつながらないので一緒に捨てる。
        rows = reads;
        more = true;
        listing = {};
      }
      seen = { id: tail.id, seq: tail.seq };
      rejoinFailed = false;
      issue = null;
    } catch (error) {
      if (from !== target || shown !== listing) return;
      rejoinFailed = true;
      // 作り直しなら、写しの id が替わったときに読み直す。
      if (!isReplaced(error)) issue = { failed: alarmReasonOf(error) };
    } finally {
      busy = false;
    }
  }

  return {
    filters,
    get rows() {
      return rows;
    },
    get listing() {
      return listing;
    },
    get more() {
      return more;
    },
    get busy() {
      return busy;
    },
    get issue() {
      return issue;
    },
    get replaced() {
      return replaced;
    },
    /** 出ている行は、種別か区分で絞ったもの。 */
    get labelled() {
      return Object.keys(submitted?.labels ?? {}).length > 0;
    },
    get loaded() {
      return loaded;
    },
    get progress() {
      return progress;
    },
    load,
  };
}

const isReplaced = (error: unknown) =>
  (error as { code?: unknown } | null)?.code === "alarm_history_changed";

/** 持ち続けている行に、「続きを読む」で足した古い行をつなぐ。無ければ同じ配列。 */
export function withOlder(
  held: readonly AlarmHistoryRead[],
  latest: readonly AlarmHistoryRead[],
): readonly AlarmHistoryRead[] {
  const last = held.at(-1);
  if (!last) return held;
  const at = latest.findIndex((row) => row.read.seq === last.read.seq);
  return at < 0 || at === latest.length - 1
    ? held
    : [...held, ...latest.slice(at + 1)];
}
