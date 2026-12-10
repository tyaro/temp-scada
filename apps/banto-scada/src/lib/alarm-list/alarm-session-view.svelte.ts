/**
 * 警報サーバーのログインを見せる窓の共通の部品（#480 P6b-3 の一覧の窓から抜き出し、
 * P6b-4b の定義の作業タブでも使う。docs/design/runtime/alarm-server-connection.md §6.1）。
 *
 * - 見せている間は host にログインを見せる窓として数えてもらう（最後の窓が閉じたら
 *   ログアウト、§9 の Q3）。
 * - host の知らせを受けた数と、見せ始めた回で、遅れた応答を捨てる（読み直し・ログアウト
 *   の応答を待つ間に新しい知らせが来ていれば、知らせ済みの状態を戻さない。#548 オーナー）。
 */
import type {
  AlarmServerSession,
  AlarmSessionPort,
} from "../alarm-server-session";

/** 応答を待ち始めたときの印。 */
export interface AlarmSessionTicket {
  readonly notices: number;
  readonly watch: number;
}

export interface AlarmSessionView {
  readonly session: AlarmServerSession | null;
  readonly logoutBusy: boolean;
  /** 今の印。応答の後に `stillAt` で照らす。 */
  ticket(): AlarmSessionTicket;
  /** 印の後に知らせも見せ直しも無い。 */
  stillAt(ticket: AlarmSessionTicket): boolean;
  /** 印の後に知らせが無ければ、セッションを無しにする（host が捨てたとき）。 */
  clearAt(ticket: AlarmSessionTicket): void;
  /** 今のセッションを読み直す。待つ間に知らせが来たか、見せ直したら捨てる。 */
  read(): Promise<void>;
  logout(): Promise<void>;
}

/** コンポーネントの初期化の中で呼ぶ（`$effect` を張る）。 */
export function trackAlarmSession(
  port: () => AlarmSessionPort | undefined,
  active: () => boolean,
): AlarmSessionView {
  let session = $state<AlarmServerSession | null>(null);
  let logoutBusy = $state(false);
  let notices = 0;
  let watch = 0;
  const ticket = (): AlarmSessionTicket => ({ notices, watch });
  const stillAt = (at: AlarmSessionTicket) =>
    at.notices === notices && at.watch === watch;
  async function read() {
    const current = port();
    if (!current) return;
    const at = ticket();
    const now = await current.current().catch(() => null);
    if (stillAt(at)) session = now;
  }
  $effect(() => {
    const current = port();
    watch += 1;
    if (!active() || !current) {
      session = null;
      return;
    }
    let disposed = false;
    let off: (() => void) | undefined;
    const watching = current.watch().catch(() => null);
    void current
      .subscribe((next) => {
        if (disposed) return;
        notices += 1;
        session = next;
      })
      .then(
        async (unlisten) => {
          if (disposed) return unlisten();
          off = unlisten;
          await read();
        },
        () => {},
      );
    return () => {
      disposed = true;
      off?.();
      void watching.then((release) => release?.());
    };
  });
  return {
    get session() {
      return session;
    },
    get logoutBusy() {
      return logoutBusy;
    },
    ticket,
    stillAt,
    clearAt(at) {
      if (stillAt(at)) session = null;
    },
    read,
    async logout() {
      const current = port();
      if (!current || logoutBusy) return;
      logoutBusy = true;
      const at = ticket();
      try {
        await current.logout();
      } finally {
        // host の知らせ（無し、または待つ間に別の窓でログインした人）が先なら、それを残す。
        if (stillAt(at)) session = null;
        logoutBusy = false;
      }
    },
  };
}
