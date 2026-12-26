import { ALARM_KEY, type AlarmLabelEdit } from "../../alarm-labels";
import type { EditCommand } from "../../editor";
import { newId } from "../../editor/model-helpers";
import type { Project } from "../../project";

/** 種別・区分の項目・表のどれを直すか（フォームの `data-target`）。 */
export type AlarmLabelFormTarget = "class" | "labelKey" | "table";

const text = (data: Pick<FormData, "get">, key: string) =>
  String(data.get(key) ?? "").trim();
const command = (edit: AlarmLabelEdit): EditCommand => ({
  type: "edit-alarm-labels",
  edit,
});
function named(data: Pick<FormData, "get">) {
  const name = text(data, "name");
  if (!name) throw new Error("名前を入力してください");
  return name;
}

/** 新しい種別・区分の項目・表。 */
export function alarmLabelAddCommand(
  data: Pick<FormData, "get">,
  target: string | undefined,
): EditCommand {
  const name = named(data);
  const key = text(data, "key");
  if (target === "class")
    return command({
      op: "add-class",
      row: { key, name, severity: "medium", ackMode: "manual" },
    });
  if (target === "labelKey")
    return command({ op: "add-label-key", row: { key, name } });
  return command({
    op: "add-table",
    row: { id: newId(), name, classes: [], view: "current" },
  });
}

/** 今ある項目の名前と訳。キーは変えない。`key` は種別・区分のキーか、表の id。 */
export function alarmLabelNameCommand(
  data: Pick<FormData, "get">,
  target: string | undefined,
  key: string | undefined,
  alarms: Project["alarms"],
  /** 訳の言語（Project の既定でない側）。 */
  locale: "ja" | "en" = "en",
): EditCommand {
  const name = named(data);
  const translation = text(data, "translatedName");
  const renamed = <T extends { name: string }>({
    nameTranslations: _,
    ...row
  }: T & { nameTranslations?: unknown }) => ({
    ...row,
    name,
    ...(translation ? { nameTranslations: { [locale]: translation } } : {}),
  });
  if (target === "class") {
    const row = alarms?.classes?.find((row) => row.key === key);
    if (row) return command({ op: "update-class", row: renamed(row) });
  } else if (target === "labelKey") {
    const row = alarms?.labelKeys?.find((row) => row.key === key);
    if (row) return command({ op: "update-label-key", row: renamed(row) });
  } else {
    const row = alarms?.tables?.find((row) => row.id === key);
    if (row) return command({ op: "update-table", row: renamed(row) });
  }
  throw new Error("種別・表・区分の項目が見つかりません");
}

/** 追加フォームのキーの形（入力欄の `pattern`）。 */
export const ALARM_KEY_PATTERN = ALARM_KEY.source.slice(1, -1);
