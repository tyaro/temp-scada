/** 編集画面に出す見本の行。実際の警報は読まない。 */
import {
  alarmSeverityText,
  alarmEventKindText,
  type AlarmHistoryRow,
  type AlarmListCurrent,
  type AlarmListRow,
} from "./alarm-list";

const row = (
  id: string,
  patch: Pick<AlarmListRow, "state" | "stateText" | "unacked" | "severity"> &
    Pick<AlarmListRow, "name" | "message" | "limitLabel" | "time">,
): AlarmListRow => ({
  conditionId: `sample-${id}`,
  occurrence: null,
  recurrence: 0,
  severityText: alarmSeverityText(patch.severity),
  unavailable: null,
  unavailableText: "",
  changedWhileUnavailable: false,
  ...patch,
});

export function sampleAlarmList(): AlarmListCurrent {
  return {
    notices: [],
    engineRow: null,
    canAck: false,
    rows: [
      row("1", {
        state: "activeUnacked",
        stateText: "未確認（発生中）",
        unacked: true,
        severity: "high",
        name: "警報の名前 1",
        message: "警報のメッセージ",
        limitLabel: "HH",
        time: "1/1 00:00:02",
      }),
      row("2", {
        state: "returnedUnacked",
        stateText: "復帰・未確認",
        unacked: true,
        severity: "medium",
        name: "警報の名前 2",
        message: "警報のメッセージ",
        limitLabel: "H",
        time: "1/1 00:00:01",
      }),
      row("3", {
        state: "activeAcked",
        stateText: "発生中",
        unacked: false,
        severity: "low",
        name: "警報の名前 3",
        message: "警報のメッセージ",
        limitLabel: null,
        time: "1/1 00:00:00",
      }),
    ],
  };
}

export function sampleAlarmHistory(): (AlarmHistoryRow & { lang: "" })[] {
  return (["acked", "returned", "occurred"] as const).map((kind, index) => ({
    seq: -index,
    time: `1/1 00:00:0${2 - index}`,
    kind,
    kindText: alarmEventKindText(kind),
    name: "警報の名前 1",
    message: "警報のメッセージ",
    limitLabel: "HH",
    limit: kind === "acked" ? "" : "90",
    value: kind === "acked" ? "" : kind === "occurred" ? "95" : "85",
    sourceTime: kind === "acked" ? "" : `1/1 00:00:0${2 - index}`,
    note: "",
    noteParts: kind === "acked" ? [{ text: "確認者 利用者の名前" }] : [],
    alarmId: "sample-1",
    otherProject: false,
    lang: "",
  }));
}
