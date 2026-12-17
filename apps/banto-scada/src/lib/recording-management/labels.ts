import type {
  DesiredAppliedComparison,
  HostPhase,
  HostIssue,
  InspectionError,
} from "../recording-management-contract";
import type { RecordingManagementState } from "./controller";
export const inspectionPhaseLabels: Record<
  RecordingManagementState["phase"],
  string
> = {
  offline: "記録管理サービスは未接続です",
  invalidContext: "接続元の対象情報を確認できません",
  contextMismatch: "接続元の対象情報が現在のProjectと一致しません",
  idle: "未照会です。照会ボタンで状態を取得します",
  loading: "管理状態を照会中です",
  ready: "照会結果を受信しました",
  cancelled: "照会を取り消しました",
  timeout: "照会の期限を過ぎました",
  serviceFailure: "管理サービスの照会に失敗しました",
  invalidResponse: "照会応答を確認できません。接続元の確認が必要です",
};
const comparisons: Record<DesiredAppliedComparison["kind"], string> = {
  unavailable: "DB照会が失敗したため比較できません",
  absent: "希望設定・DB適用設定ともにありません",
  localAbsent: "Projectに希望設定はなく、DBには適用済み設定があります",
  notApplied: "希望設定はDBに未適用です",
  differentPlan: "希望設定とDB適用設定の計画IDが異なります",
  sameRevisionConflict: "同じ計画ID・希望設定版で内容が異なります（競合）",
  matches: "希望設定とDB適用設定は一致しています",
  localNewer: "Projectの希望設定版がDBより新しい状態です",
  localOlder: "Projectの希望設定版がDBより古い状態です",
};
export function comparisonLabel(value: DesiredAppliedComparison): string {
  return (
    comparisons[value.kind] +
    ("sameContent" in value
      ? value.sameContent
        ? "（版以外の内容は一致）"
        : "（内容にも差があります）"
      : "")
  );
}
export const hostPhaseLabels: Record<HostPhase, string> = {
  idle: "待機",
  starting: "起動受付後",
  running: "記録worker稼働",
  stopping: "停止処理中",
  finishedUnjoined: "worker終了・join未完了",
  joined: "join完了",
  faulted: "異常",
  noStore: "store未保持",
  retaining: "保持処理中",
  managingPlan: "計画管理処理中",
};
export const hostIssueLabels: Record<HostIssue, string> = {
  none: "報告された障害なし",
  clock: "時計",
  source: "値の取得元",
  store: "保存先",
  invalidObservation: "不正な観測",
  arithmeticOverflow: "演算の範囲超過",
  unclassified: "分類未提供",
};
export const inspectionErrorLabels: Record<InspectionError, string> = {
  unavailable: "取得不能",
  busy: "使用中",
  cancelled: "取消",
  deadlineExceeded: "期限切れ",
  budgetExceeded: "照会上限超過",
  corruptData: "整合性エラー",
  needsReopen: "再openが必要",
  readerUnusable: "reader使用不能",
  projectionFailed: "表示用データへの変換失敗",
  internal: "内部エラー",
};
export const knownFlag = (value: boolean | null) =>
  value === null ? "未提供" : value ? "必要 / あり" : "不要 / なし";

/** The administrator's recording control actions (product-owner design §5). */
export type RecordingControlAction =
  "setup" | "resume" | "reconfigure" | "stop" | "rebind" | "retention";
const actionNames: Record<RecordingControlAction, string> = {
  setup: "初回設定",
  resume: "記録の再開",
  reconfigure: "停止中の計画の適用",
  stop: "記録の停止",
  rebind: "記録操作の対象の付け替え",
  retention: "古い記録の削除",
};
/** The host's error kinds of the recording control commands (product-owner
 * design §5); the ones whose meaning differs by command come first. */
const actionErrors: Record<RecordingControlAction, Record<string, string>> = {
  setup: {
    not_allowed:
      "初回設定はできません（DBに別の適用済み設定があるか、記録が止まっていないか、認証の移行中です）",
  },
  resume: {
    not_allowed:
      "記録を再開できません（記録中か、記録の操作を切り替えている途中か、認証の移行中です）",
    no_recording_plan:
      "DBに適用済みの記録計画がありません。初回設定を使ってください",
    retention_pending:
      "古い記録の削除が途中で止まっています。先に削除を終えてから再開してください",
    plan_disabled:
      "DBに適用済みの計画が無効（enabled: false）です。Projectで有効にし、「停止中に計画を適用」を先に実行してください",
  },
  reconfigure: {
    not_allowed:
      "停止中の計画の適用はできません（記録中か、記録の操作を切り替えている途中か、DBに適用済みの計画がありません。DBに計画がないときは初回設定を使ってください）",
  },
  stop: {
    not_allowed: "記録を停止できません（記録していません）",
    recording_changed:
      "確認した後に記録が止まったか、別の記録に替わったので、停止していません。状態を照会し直してください",
    failed: "記録の停止を確認できませんでした。状態を照会して確かめてください",
  },
  rebind: {
    not_allowed:
      "記録操作の対象を付け替えられません（記録中でないか、記録操作の受付がないか、認証の移行中です）",
    busy: "記録操作画面の変更が終わっていません。変更を確定するか破棄してからやり直してください",
  },
  retention: {
    retention_changed:
      "確認した後に記録DBの状態が変わったので、何も消していません。内容を確かめ直してください",
    not_allowed:
      "記録が止まっていないか、保持期間が決まっていないか、認証の移行中なので、何も消していません",
    busy: "別の記録操作の実行中か、記録の変更が終わっていないので、何も消していません。少し待ってからやり直してください",
    audit_unavailable:
      "実行の記録（監査）を残せないので、何も消していません。ディスクの空きを確かめてください",
    store_failed:
      "記録DBを使えなくなりました。アプリを再起動し、ここで削除の状態を確かめてください",
    invalid_response: "削除できる範囲を確認できませんでした",
  },
};
const controlErrors: Record<string, string> = {
  busy: "別の記録操作の実行中か、記録の変更が終わっていません。少し待ってからやり直してください",
  no_recording_plan: "Projectに記録の希望設定がありません",
  plan_disabled: "Projectの記録の希望設定が無効（enabled: false）です",
  invalid_plan: "Projectの記録の希望設定を確認できません",
  plan_conflict:
    "計画の版がDBと合いません。Projectの計画のrevisionを上げてから適用してください",
  hub_not_configured: "Hubの接続先が保存されていません",
  hub_unauthorized: "HubがAPIキーを受け付けませんでした",
  hub_unavailable: "Hubから現在値を取得できませんでした",
  tags_unresolved: "希望設定のタグがHubのカタログにありません",
  resolution_mismatch:
    "Hubのタグの型・取得元が希望設定または登録済みの対応と合いません",
  store_failed:
    "記録DBへの保存に失敗しました。保存できたかどうかは次の実行で確かめます。もう一度実行してください",
  start_failed: "記録を受け付けましたが、開始前に停止しました",
  recordingUnavailable: "記録DBを開けていません",
  invalid_project: "Projectを確認できません",
  unauthorized: "ログインが必要です",
  forbidden: "管理者だけが実行できます",
};
export function controlErrorLabel(
  action: RecordingControlAction,
  kind: string,
): string {
  return (
    actionErrors[action][kind] ??
    controlErrors[kind] ??
    `${actionNames[action]}に失敗しました（${kind}）`
  );
}
export function setupErrorLabel(kind: string): string {
  return controlErrorLabel("setup", kind);
}
