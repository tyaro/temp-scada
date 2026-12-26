import type { AlarmSnapshot } from "./alarm-mirror";
import { alarmTextOf, type AlarmText, type AlarmTexts } from "./alarm-text";
import type { DisplayLocale } from "./localization.svelte";
import { provisionalGateView, type AlarmOverride } from "./provisional-gate";
import {
  snapshotOf,
  type AlarmSourceName,
  type ProvisionalGateStatus,
  type ServerAlarmSnapshot,
  type ServerMirrorCondition,
} from "./server-alarm-feed";

/**
 * ブラウザ運転端末の工程図へ配る警報の状態。server の `alarmDisplay`
 * （`crates/scada-server/src/http/browser/operator.rs`）を、本体の画面と同じ
 * `AlarmSnapshot` と帯の文へ写す。5 秒ごとの全体の写しで、差分は無い。
 */
export interface BrowserAlarmDisplay {
  readonly source: AlarmSourceName;
  /** 警報サーバーの設定の id。履歴の照会先が替わったことを見分ける。 */
  readonly connectionId?: string | null;
  readonly state: string;
  readonly lastReceivedMs: number | null;
  readonly provisionalGate: ProvisionalGateStatus | null;
  /** 今の状態の写し。server が持っていなければ null（理由は `state`）。 */
  readonly mirror: BrowserMirror | null;
}

/**
 * condition には、適用済みの訳のうち今の写しの定義に合うものを server が `texts` として
 * 添える（#607 L5b-3）。`name`・`message` は原文のまま。言語を選ぶのは画面。
 */
type BrowserMirror = Omit<
  NonNullable<ServerAlarmSnapshot["mirror"]>,
  "conditions"
> & {
  readonly conditions: readonly (ServerMirrorCondition & {
    readonly texts?: AlarmTexts[string];
  })[];
};

function textsOf(mirror: BrowserMirror | null): AlarmTexts | null {
  const entries = (mirror?.conditions ?? []).flatMap(({ id, texts }) =>
    texts ? [[id, texts] as const] : [],
  );
  return entries.length ? Object.fromEntries(entries) : null;
}

/** 監視一覧（`browser.js`）の 1 行の名前とメッセージ。選び方は工程図の帯と同じ。 */
export function browserAlarmRowText(
  row: {
    readonly name: string;
    readonly message?: string | null;
    readonly texts?: AlarmTexts[string];
  },
  locale: DisplayLocale,
): AlarmText {
  const display = { name: row.name, message: row.message ?? "" };
  return alarmTextOf(
    { displays: { row: display }, texts: row.texts ? { row: row.texts } : {} },
    "row",
    locale,
  );
}

export function browserAlarmView(display: BrowserAlarmDisplay | undefined): {
  snapshot: AlarmSnapshot;
  override: AlarmOverride | null;
} {
  const mirror = display?.mirror ?? null;
  const snapshot = snapshotOf({
    source: display?.source ?? null,
    connected: true,
    current: mirror !== null,
    awaiting: display ? null : "connecting",
    error: null,
    status: display
      ? {
          instanceId: "",
          mirrorGeneration: 0,
          connectionId: null,
          state: display.state,
          hasMirror: mirror !== null,
          current: mirror !== null,
          lastReceivedMs: display.lastReceivedMs,
          reason: null,
          alarmSource: display.source,
        }
      : null,
    mirror,
    texts: textsOf(mirror),
    buzzer: "quiet",
    buzzerSound: null,
  });
  return {
    // 対応版の印（履歴の位置）を渡す。種別の表に分けるかどうかを、本体と同じに決めるため。
    snapshot:
      snapshot.server && mirror?.history
        ? {
            ...snapshot,
            server: { ...snapshot.server, history: mirror.history },
          }
        : snapshot,
    override:
      provisionalGateView(display?.provisionalGate, { shared: true })?.kind ??
      (display?.source === "provisional" ? "sharedProvisional" : null),
  };
}
