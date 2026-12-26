import {
  silenceNoteText,
  stopAlarmBuzzer,
  type SilencePolicy,
  type SilenceNote,
} from "./silence";
import type { AlarmServerSession } from "../alarm-server-session";
import { untrack } from "svelte";
import { AlarmMirror, type AlarmSnapshot } from "../alarm-mirror";
import {
  tailOfChange,
  tailOfSnapshot,
  type AlarmHistoryTail,
} from "./alarm-history-tail";
import { alarmHealthy, alarmStatusLabel } from "./alarm-status";
import { AlarmRefreshQueue } from "../alarm-refresh-queue";
import { alarmSoundFallbackNotice } from "../alarm-settings";
import {
  setAlarmViewOverride,
  setAlarmViewReadError,
  setAlarmViewSnapshot,
} from "../alarm-view-state.svelte";
import { nextAlarmMissedNotice, type AlarmMissedNotice } from "../alarm-list";
import type { DisplayLocale } from "../localization.svelte";
import * as m from "../paraglide/messages.js";
import { alarmOverrideText, type AlarmOverride } from "../provisional-gate";
import type { AlarmFeed } from "../project-file-service";

/**
 * 警報の host（alarm feed）を購読し、snapshot と取得の失敗を持つ controller。
 * Editor（App）と Runtime の窓が同じものを使う（警報設計 §5.2・Runtime モード設計 §6-4）。
 *
 * - feed が変わるたびに購読し直す。change は mirror に当て、追えないときは取り直す。
 *   mirror は feed ごとに新しくする（暫定 Engine と server の写しで位置の数え方が違う、#480 P6b-2b）。
 * - 購読に失敗したら `subscribeError` を持ち、間隔を延ばしながら張り直す。`refresh()` でもすぐ試す。
 *   その間も snapshot は取る（一覧・帯は出す）が、張り直せるまで上端は「変化を受け取れません」のまま。
 * - 張れた（張り直せた）後は、その後に取り始めた snapshot を受け取るまで「再同期中」にする
 *   （購読していない間の警報は変化として届き直さないので、それまでの一覧・帯は古いかもしれない）。
 * - 取得した snapshot を画面側の表示（小札・帯）へ配る（`setAlarmViewSnapshot`）。
 * - scada-server の写しで、この端末が知らせを取りこぼして回復した間を、利用者が消すか
 *   履歴を開くまで持つ（`missed`、#480 P6b-2c）。feed が変われば捨てる。
 *
 * 部品の初期化中（`$effect` を張れる所）で作ること。
 */
/** 購読の張り直しの間隔（失敗のたびに倍にし、上限で止める）。 */
export const ALARM_SUBSCRIBE_RETRY_MS = { first: 2_000, max: 30_000 };

export function createAlarmFeedController(options: {
  feed: () => AlarmFeed | undefined;
  silencePolicy: () => SilencePolicy;
  /** いま表示している Project の ID（別の Project を監視中かの判定）。 */
  projectId: () => string;
  /** ブザー停止の失敗など、利用者へ知らせる文。 */
  onerror: (message: string) => void;
  /**
   * Engine の状態の代わりに上端・帯へ出すもの（切替の保留・警報サーバーの判定・
   * `provisional` の共有の端末、#480 P6b-5b）。null なら今の状態のまま。
   */
  override?: () => AlarmOverride | null;
  /** `label`・`soundNotice` の言語（Runtime が渡す）。無ければ日本語。 */
  locale?: () => DisplayLocale;
}) {
  const locale = $derived(options.locale?.() ?? "ja");
  let queue: AlarmRefreshQueue<AlarmSnapshot> | null = null;
  let snapshot = $state<AlarmSnapshot | null>(null);
  /** `snapshot` を取った feed。feed が替わってから取り直すまでは null（前の feed の写しが残る）。 */
  let snapshotFeed = $state.raw<AlarmFeed | null>(null);
  /** 受けた知らせの数（現在の行が変わらないものも含む）。履歴の読み直しの合図に使う。 */
  let received = $state(0);
  /** 配信で届いた履歴の続き（#480 L1）。写しと同じ時点のものだけを見せる。 */
  let historyTail = $state.raw<AlarmHistoryTail | null>(null);
  let readError = $state<string | null>(null);
  let subscribeError = $state<string | null>(null);
  /** 購読が張れていなければ張り直す（feed ごとの effect が入れる）。 */
  let ensureSubscribed: (() => void) | null = null;
  let unavailableReason = $state<string | null>(null);
  /**
   * 購読を張った（張り直した）後に取り始めた snapshot をまだ受け取っていない。
   * 購読の回復と表示の同期を分ける（購読していない間の警報は変化として届き直さない）。
   */
  let resyncing = $state(true);
  const noMissed: AlarmMissedNotice = { seenId: 0, shown: null };
  let missedNotice = $state.raw<AlarmMissedNotice>(noMissed);

  const override = $derived(options.override?.() ?? null);
  const computedLabel = $derived(
    alarmStatusLabel(
      snapshot,
      readError,
      unavailableReason,
      options.projectId(),
      subscribeError,
      resyncing,
      locale,
    ),
  );
  /** 監視中で、知らせることが何も無い。 */
  const label = $derived(
    override
      ? m.alarm_status(
          { status: alarmOverrideText(override, locale) },
          { locale },
        )
      : computedLabel,
  );
  const healthy = $derived(
    !override &&
      alarmHealthy(snapshot, options.projectId(), subscribeError, resyncing),
  );
  const soundNotice = $derived(
    alarmSoundFallbackNotice(snapshot?.buzzerSound, locale),
  );

  function refresh() {
    ensureSubscribed?.();
    queue?.refresh();
  }

  // 小札などの画面側の表示へ配る（編集・プレビュー・運転表示で同じ状態）。
  $effect(() => setAlarmViewSnapshot(snapshot));
  $effect(() => setAlarmViewReadError(readError));
  $effect(() => setAlarmViewOverride(override));
  $effect(() => {
    const next = nextAlarmMissedNotice(
      untrack(() => missedNotice),
      snapshot?.server?.missed,
    );
    if (next !== untrack(() => missedNotice)) missedNotice = next;
  });
  $effect(() => {
    const feed = options.feed();
    missedNotice = noMissed;
    snapshotFeed = null;
    historyTail = null;
    if (!feed) return;
    const mirror = new AlarmMirror();
    let tail: AlarmHistoryTail | null = null;
    /**
     * 購読が張れた時点で始まっていた読取の数。これより後に始まった読取の結果を
     * 受け取ったら同期できた（張れるまでは無限大で、どの結果でも終わらない）。
     */
    let syncAfter = Number.POSITIVE_INFINITY;
    resyncing = true;
    const current = new AlarmRefreshQueue(
      () => feed.snapshot(),
      (next, seq) => {
        readError = null;
        if (mirror.acceptSnapshot(next)) {
          snapshot = mirror.current;
          snapshotFeed = feed;
          historyTail = tail = tailOfSnapshot(tail, next);
        }
        if (seq > syncAfter) resyncing = false;
      },
      (error) => (readError = String(error)),
    );
    queue = current;
    let disposed = false;
    let unsubscribe: (() => void) | undefined;
    let subscribing = false;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let retryDelay = ALARM_SUBSCRIBE_RETRY_MS.first;
    const subscribe = () => {
      if (disposed || subscribing || unsubscribe) return;
      subscribing = true;
      clearTimeout(retryTimer);
      retryTimer = undefined;
      void feed
        .subscribe(
          (change) => {
            if (disposed) return;
            received += 1;
            const decision = mirror.acceptChange(change);
            tail = tailOfChange(tail, change);
            // 取り直すときは、続きも新しい写しと一緒に見せる（行の名前を今の定義で引く）。
            if (decision === "refresh") return current.refresh();
            if (decision === "applied") snapshot = mirror.current;
            historyTail = tail;
          },
          () => {
            if (!disposed) received += 1;
            current.refresh();
          },
        )
        .then(
          (off) => {
            subscribing = false;
            if (disposed) return off();
            unsubscribe = off;
            subscribeError = null;
            retryDelay = ALARM_SUBSCRIBE_RETRY_MS.first;
            // 張る前から走っている読取では同期を終えない（queue は後から必ず読み直す）。
            syncAfter = current.started;
            resyncing = true;
            current.refresh();
          },
          (error) => {
            subscribing = false;
            if (disposed) return;
            subscribeError = String(error);
            retryTimer = setTimeout(subscribe, retryDelay);
            retryDelay = Math.min(retryDelay * 2, ALARM_SUBSCRIBE_RETRY_MS.max);
            // 変化は届かないが、いまの状態は取って一覧・帯に出す。
            current.refresh();
          },
        );
    };
    ensureSubscribed = subscribe;
    subscribe();
    return () => {
      disposed = true;
      clearTimeout(retryTimer);
      current.dispose();
      if (queue === current) queue = null;
      if (ensureSubscribed === subscribe) ensureSubscribed = null;
      subscribeError = null;
      resyncing = true;
      unsubscribe?.();
    };
  });

  async function stopBuzzer(
    session?: AlarmServerSession | null,
  ): Promise<SilenceNote | null> {
    const feed = options.feed();
    if (!feed?.silenceBuzzer) return null;
    const shown = readError || subscribeError || resyncing ? null : snapshot;
    const policy = options.silencePolicy();
    const sessionFeed = feed.alarmSession;
    const actor =
      session === undefined && shown?.server && sessionFeed
        ? () => sessionFeed.current()
        : (session ?? null);
    try {
      return await stopAlarmBuzzer(
        feed,
        shown,
        policy,
        actor,
        () => feed === options.feed(),
      );
    } catch {
      return "failed";
    } finally {
      refresh();
    }
  }
  return {
    get snapshot() {
      return snapshot;
    },
    /** `snapshot` が今の feed から取ったもの。違う間は、出ている行を ACK に使わない。 */
    get snapshotCurrent() {
      return snapshotFeed !== null && snapshotFeed === options.feed();
    },
    get received() {
      return received;
    },
    get historyTail() {
      return historyTail;
    },
    /** 変化を受け取れていて、写しが追いついている。 */
    get synced() {
      return !resyncing && !subscribeError && !readError;
    },
    get readError() {
      return readError;
    },
    /** 変化の購読を張れなかった理由（張り直せたら null）。 */
    get subscribeError() {
      return subscribeError;
    },
    /** 適用などで host が返した「監視できない理由」（snapshot が動いていない間だけ文に出る）。 */
    get unavailableReason() {
      return unavailableReason;
    },
    set unavailableReason(reason: string | null) {
      unavailableReason = reason;
    },
    get label() {
      return label;
    },
    get healthy() {
      return healthy;
    },
    get soundNotice() {
      return soundNotice;
    },
    /** この端末の取りこぼしの間（消すか履歴を開くまで）。 */
    get missed() {
      return missedNotice.shown;
    },
    dismissMissed() {
      missedNotice = { ...missedNotice, shown: null };
    },
    /** ブザー停止を host が受け付けるか。 */
    get canSilence() {
      return !!options.feed()?.silenceBuzzer;
    },
    refresh,
    stopBuzzer,
    silenceBuzzer() {
      void stopBuzzer().then((issue) => {
        if (issue) options.onerror(silenceNoteText(issue));
      });
    },
  };
}

export type AlarmFeedController = ReturnType<typeof createAlarmFeedController>;
