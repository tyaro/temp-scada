import { getContext, setContext } from "svelte";
import type { AlarmSnapshot } from "../alarm-mirror";
import type { AlarmFeed } from "../project-file-service";
import type { AlarmSessionView } from "./alarm-session-view.svelte";

/**
 * 画面に置く警報の一覧が ACK を送る先（アラーム一覧の窓と同じ feed・利用者・取り直し）。
 * 窓を持つ App と Runtime だけが渡す。無ければ部品は ACK を出さない（ブラウザの運転端末）。
 * 仕様: docs/design/graphics/event-list-part.md の「ACK」
 */
export interface AlarmAckHost {
  feed: () => AlarmFeed | undefined;
  snapshot: () => AlarmSnapshot | null;
  /** `snapshot` が今の `feed` から取ったもの。 */
  snapshotCurrent: () => boolean;
  allowScadaAck: () => boolean;
  ackGeneration: () => number | undefined;
  /** 見ている利用者とログインの印。 */
  viewer: () => string;
  onrefresh: () => void;
}
const key = Symbol("alarm ack host");

/** 部品の初期化中に呼ぶ。中身は関数で渡し、使うときに読む。 */
export function provideAlarmAckHost(host: AlarmAckHost): void {
  setContext(key, host);
}

export function getAlarmAckHost(): AlarmAckHost | undefined {
  return getContext<AlarmAckHost | undefined>(key);
}

/**
 * 警報サーバーのログインを持たない見せ方。常に見えている部品がログインを抱えると、
 * 「最後の窓が閉じたらログアウト」が効かなくなるので、部品はログインを読まない。
 */
export const NO_ALARM_SESSION: AlarmSessionView = {
  session: null,
  logoutBusy: false,
  ticket: () => ({ notices: 0, watch: 0 }),
  stillAt: () => true,
  clearAt: () => {},
  read: async () => {},
  logout: async () => {},
};

/**
 * 選択と結果が同じ相手のものかを見分ける印。Project・接続・Engine の世代・利用者・
 * 権限のどれかが変われば変わる。
 */
export function alarmAckScope(host: AlarmAckHost, projectId: string): string {
  const snapshot = host.snapshot();
  return JSON.stringify([
    projectId,
    snapshot?.monitored?.projectId ?? null,
    snapshot?.applied?.projectId ?? null,
    snapshot?.applied?.projectRevision ?? null,
    snapshot?.server?.connectionId ?? null,
    snapshot?.server?.scadaAck ?? null,
    snapshot?.engine?.session.id ?? null,
    snapshot?.engine?.session.generation ?? null,
    host.allowScadaAck(),
    host.ackGeneration() ?? null,
    host.viewer(),
  ]);
}
