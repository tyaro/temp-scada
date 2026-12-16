import type { AlarmSnapshot } from "./alarm-mirror";
import {
  provisionalGateView,
  SHARED_PROVISIONAL_TEXT,
} from "./provisional-gate";
import {
  snapshotOf,
  type AlarmSourceName,
  type ProvisionalGateStatus,
  type ServerAlarmSnapshot,
} from "./server-alarm-feed";

/**
 * ブラウザ運転端末の工程図へ配る警報の状態。server の `alarmDisplay`
 * （`crates/scada-server/src/http/browser/operator.rs`）を、本体の画面と同じ
 * `AlarmSnapshot` と帯の文へ写す。5 秒ごとの全体の写しで、差分は無い。
 */
export interface BrowserAlarmDisplay {
  readonly source: AlarmSourceName;
  readonly state: string;
  readonly lastReceivedMs: number | null;
  readonly provisionalGate: ProvisionalGateStatus | null;
  /** 今の状態の写し。server が持っていなければ null（理由は `state`）。 */
  readonly mirror: ServerAlarmSnapshot["mirror"];
}

export function browserAlarmView(display: BrowserAlarmDisplay | undefined): {
  snapshot: AlarmSnapshot;
  override: string | null;
} {
  const mirror = display?.mirror ?? null;
  return {
    snapshot: snapshotOf({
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
      buzzer: "quiet",
      buzzerSound: null,
    }),
    override:
      provisionalGateView(display?.provisionalGate, { shared: true })
        ?.heading ??
      (display?.source === "provisional" ? SHARED_PROVISIONAL_TEXT : null),
  };
}
