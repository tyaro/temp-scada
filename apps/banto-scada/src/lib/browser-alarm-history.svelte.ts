import { ALARM_CONNECTION_CHANGED } from "./alarm-list/alarm-history-source.svelte";
import { browserAlarmView, type BrowserAlarmDisplay } from "./browser-alarms";
import type { provideAlarmHistory } from "./alarm-list/alarm-history-source.svelte";
import type { AlarmHistoryQuery } from "./project-file-service";
import { historyReadsOf, type ServerAlarmHistory } from "./server-alarm-feed";

/** 殻（`browser.js`）の読み手。出来事の種類は、条件があれば server が警報のものに絞る。 */
export type BrowserAlarmHistoryRead = (
  connectionId: string,
  conditions: {
    readonly labels?: AlarmHistoryQuery["labels"];
    readonly missing?: AlarmHistoryQuery["labelMissing"];
  },
) => Promise<unknown>;

/**
 * ブラウザの運転端末で、画面に置く「警報の履歴」を読むための供給元。
 * 行は殻（`browser.js`）の `alarmHistory` で読み、読み直しの合図は工程図へ届く警報の写しから作る。
 * 仕様: docs/design/graphics/event-list-part.md の「端末ごとの違い」
 */
export function createBrowserAlarmHistory(
  /** 画面の写しの接続の id と、出す表の種別の条件を付けて読む。 */
  read: BrowserAlarmHistoryRead,
  projectId: string,
) {
  let snapshot = $state.raw<ReturnType<typeof browserAlarmView>["snapshot"]>();
  let state = $state<string | null>(null);
  let received = $state(0);
  // 配信は同じ `display` を書き換えるので、写しの位置を文字列で覚えて比べる。
  let position = "";
  let connection: string | null = null;
  const feed = {
    // 行は写しの適用の名前で描くので、写しと同じ接続の行だけを採る。
    history: async ({ labels, labelMissing }: AlarmHistoryQuery) => {
      const shown = connection;
      if (shown === null) throw new Error(ALARM_CONNECTION_CHANGED);
      const page = (await read(shown, {
        ...(labels ? { labels } : {}),
        ...(labelMissing ? { missing: labelMissing } : {}),
      })) as ServerAlarmHistory;
      if (page.connectionId !== shown || connection !== shown)
        throw new Error(ALARM_CONNECTION_CHANGED);
      return historyReadsOf(page);
    },
  };
  const options: Parameters<typeof provideAlarmHistory>[0] = {
    feed: () => feed,
    alarms: {
      get snapshot() {
        return snapshot ?? null;
      },
      // 警報サーバーの履歴だけを読む（本体の暫定 Engine の履歴の口は無い）。
      get snapshotCurrent() {
        return snapshot !== undefined && !!snapshot.server?.connectionId;
      },
      get received() {
        return received;
      },
      get synced() {
        return state === "live";
      },
    },
    projectId: () => projectId,
    // 利用者・権限・端末が変わると、殻が工程図を閉じて開き直す。
    viewer: () => "",
  };
  return {
    options,
    /** 工程図へ届いた警報の写し。 */
    receive(display: BrowserAlarmDisplay | undefined) {
      if (display?.source !== "alarmServer") {
        snapshot = undefined;
        state = null;
        position = "";
        connection = null;
        return;
      }
      const view = browserAlarmView(display).snapshot;
      connection = display.connectionId ?? null;
      snapshot = view.server
        ? {
            ...view,
            server: {
              ...view.server,
              current: display.state === "live",
              connectionId: connection,
            },
          }
        : view;
      state = display.state;
      const { mirror } = display;
      const next = JSON.stringify([
        display.connectionId,
        display.state,
        mirror?.session.id,
        mirror?.session.generation,
        mirror?.seq,
      ]);
      if (next !== position) received += 1;
      position = next;
    },
  };
}
