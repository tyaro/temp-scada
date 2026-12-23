import type { AlarmSnapshot } from "../alarm-mirror";
import { alarmStatusText } from "../alarm-banner";
import type { DisplayLocale } from "../localization.svelte";
import * as m from "../paraglide/messages.js";
import { serverAlarmReasonHeading } from "../server-alarm-reasons";
import { heldEngineStatusText } from "../provisional-gate";

/** 警報サーバーの Engine の警告（scada-server の写しだけ、§5.1）。 */
function serverEngineWarnings(
  snapshot: AlarmSnapshot,
  locale: DisplayLocale = "ja",
): string[] {
  const engine = snapshot.server?.engine;
  if (!engine) return [];
  return [
    ...(engine.state === "reconciling"
      ? [m.alarm_status_reconciling({}, { locale })]
      : []),
    ...(engine.storeError !== null
      ? [m.alarm_status_store_error({}, { locale })]
      : []),
  ];
}

/**
 * 上端（Editor のステータス・Runtime の上端）に出す警報の状態の文。
 * `unavailable` は適用で host が返した理由、`readError` は snapshot を取れなかった理由、
 * `subscribeError` は変化の購読を張れなかった理由（張り直せるまで残す）。
 * `resyncing` は購読を張った（張り直した）後、その後に取り始めた snapshot をまだ受け取っていない間。
 * 購読していない間の警報は変化として届き直さないので、それまでの表示は古いかもしれない。
 */
export function alarmStatusLabel(
  snapshot: AlarmSnapshot | null,
  readError: string | null,
  unavailableReason: string | null,
  projectId: string,
  subscribeError: string | null = null,
  resyncing = false,
  locale: DisplayLocale = "ja",
): string {
  const say = { locale };
  const label = (status: string) => m.alarm_status({ status }, say);
  const unavailable = unavailableReason ?? readError ?? subscribeError;
  if (unavailable && snapshot?.status !== "running") {
    if (unavailable === "terminalUnavailable")
      return label(m.alarm_status_terminal_unavailable({}, say));
    if (unavailable === "noDataDir")
      return label(m.alarm_status_no_data_dir({}, say));
    if (unavailable === "auth_phase_unavailable")
      return label(m.alarm_status_auth_changing({}, say));
  }
  if (readError) return label(m.alarm_status_read_error({}, say));
  // A snapshot alone goes stale: new alarms only arrive via the subscription.
  if (subscribeError) return label(m.alarm_status_subscribe_error({}, say));
  if (!snapshot) return label(m.alarm_status_loading({}, say));
  // Subscribed again, but the shown snapshot predates it: missed alarms are not redelivered.
  if (resyncing) return label(m.alarm_status_resyncing({}, say));
  // scada-server の写しの理由は 1 段目の文（詳しくは帯・一覧の窓、§5.1）。
  const serverReason = serverAlarmReasonHeading(
    snapshot.status !== "running"
      ? snapshot.status
      : (snapshot.engine?.unavailable ?? ""),
    locale,
  );
  if (serverReason)
    return label(
      m.alarm_status_unmonitored_reason({ reason: serverReason }, say),
    );
  // 警報サーバーのために止めている暫定 Engine（#480 P6b-5b）。「停止」と書かない。
  const held = heldEngineStatusText(snapshot.status, locale);
  if (held) return label(held);
  if (snapshot.status !== "running")
    return label(alarmStatusText(snapshot.status, locale));
  // Not monitoring outranks the history outage; both are shown together.
  const history = snapshot.historyWriteFailure
    ? m.alarm_status_history_error(
        { count: snapshot.historyWriteFailure.unrecordedEvents },
        say,
      )
    : null;
  if (snapshot.engine?.unavailable)
    return history
      ? label(
          m.alarm_status_unmonitored({}, say) +
            m.alarm_separator({}, say) +
            history,
        )
      : label(m.alarm_status_unmonitored({}, say));
  // Evaluation continues while rereads fail, until the streak's limit.
  const reread = snapshot.rereadFailure
    ? m.alarm_status_reread_error(
        { count: snapshot.rereadFailure.failures },
        say,
      )
    : null;
  const warnings = [history, reread, ...serverEngineWarnings(snapshot, locale)]
    .filter(Boolean)
    .join(m.alarm_separator({}, say));
  if (warnings) return label(warnings);
  if (snapshot.monitored?.projectId !== projectId)
    return label(m.alarm_status_other_project({}, say));
  if (snapshot.pendingUnknown)
    return label(m.alarm_status_pending_unknown({}, say));
  if (snapshot.pendingConditionChanges)
    return label(m.alarm_status_pending_conditions({}, say));
  if (snapshot.pendingDisplayChanges)
    return label(m.alarm_status_pending_displays({}, say));
  return label(m.alarm_status_monitoring({}, say));
}

/** 監視中で、知らせることが何も無い（上端の表示を通常の色にする）。 */
export function alarmHealthy(
  snapshot: AlarmSnapshot | null,
  projectId: string,
  subscribeError: string | null = null,
  resyncing = false,
): boolean {
  return (
    !subscribeError &&
    !resyncing &&
    snapshot?.status === "running" &&
    snapshot.monitored?.projectId === projectId &&
    !snapshot.engine?.unavailable &&
    !snapshot.historyWriteFailure &&
    !snapshot.rereadFailure &&
    serverEngineWarnings(snapshot).length === 0 &&
    !snapshot.pendingConditionChanges &&
    !snapshot.pendingDisplayChanges &&
    !snapshot.pendingUnknown
  );
}
