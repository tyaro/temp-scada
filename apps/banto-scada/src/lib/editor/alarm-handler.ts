import {
  hasAlarmTranslation,
  leadingChars,
  normalizeAlarms,
  uniqueAlarmName,
} from "../alarms";
import { applyAlarmLabelEdit } from "../alarm-labels";
import { enableProjectTranslation } from "../screen-localization";
import type { Project } from "../project";
import { validateAlarmBadgeTarget } from "../alarm-badge";
import { eventListTableId } from "../event-list";
import { alarmReferences, validateAlarmColorTarget } from "../alarm-references";
import type { ProjectCommand } from "./commands";
import { newId } from "./model-helpers";

type AlarmCommand = Extract<
  ProjectCommand,
  {
    type:
      | "add-alarm-definition"
      | "update-alarm-definition"
      | "duplicate-alarm-definition"
      | "remove-alarm-definition"
      | "import-alarm-definitions"
      | "set-alarm-blink"
      | "edit-alarm-labels";
  }
>;

/** 候補の Project だけを変える。検査は applyCommand（parseProject）に任せる。 */
export function applyAlarmCommand(next: Project, command: AlarmCommand): void {
  const alarms = next.alarms ?? { definitions: [] };
  const definitions = alarms.definitions;
  const index = (id: string) => {
    const at = definitions.findIndex((row) => row.id === id);
    if (at < 0) throw new Error("警報の定義が見つかりません");
    return at;
  };
  switch (command.type) {
    case "add-alarm-definition":
      definitions.push(structuredClone(command.definition));
      if (hasAlarmTranslation(command.definition))
        enableProjectTranslation(next);
      break;
    case "update-alarm-definition":
      definitions[index(command.definition.id)] = structuredClone(
        command.definition,
      );
      if (hasAlarmTranslation(command.definition))
        enableProjectTranslation(next);
      break;
    case "duplicate-alarm-definition": {
      const at = index(command.definitionId);
      const copy = structuredClone(definitions[at]);
      copy.id = command.id;
      copy.name = uniqueAlarmName(
        definitions,
        `${leadingChars(copy.name, 96)} コピー`,
      );
      for (const [locale, suffix] of [
        ["en", "copy"],
        ["ja", "コピー"],
      ] as const) {
        const name = copy.nameTranslations?.[locale];
        if (name)
          copy.nameTranslations = {
            [locale]: uniqueAlarmName(
              definitions.map((row) => ({
                name: row.nameTranslations?.[locale] ?? "",
              })),
              `${leadingChars(name, 95).trimEnd()} ${suffix}`,
            ),
          };
      }
      definitions.splice(at + 1, 0, copy);
      break;
    }
    case "remove-alarm-definition":
      definitions.splice(index(command.definitionId), 1);
      break;
    case "import-alarm-definitions":
      for (const row of command.definitions) {
        const definition = structuredClone(row);
        if (definition.id) definitions[index(definition.id)] = definition;
        else definitions.push({ ...definition, id: newId() });
        if (hasAlarmTranslation(definition)) enableProjectTranslation(next);
      }
      break;
    case "set-alarm-blink":
      alarms.blinkUnacked = command.blinkUnacked;
      break;
    case "edit-alarm-labels":
      applyAlarmLabelEdit(alarms, command.edit);
      if ("row" in command.edit && command.edit.row.nameTranslations)
        enableProjectTranslation(next);
      break;
  }
  const normalized = normalizeAlarms(alarms);
  if (normalized) next.alarms = normalized;
  else delete next.alarms;
  // 小札・数値の文字が指す定義（小札は限界も）を消す変更は、parseProject の検査より先に
  // 使用中の配置を示して止める。数値の文字は定義の id だけを見るので、種類・限界の変更では
  // 壊れない。数値の文字が壊れるとき（定義の削除）は小札と 1 つの一覧で示す。
  // 仕様: docs/design/graphics/alarm-value-color.md「参照の保護と clipboard」
  const current = next.alarms?.definitions ?? [];
  const broken = next.screens.flatMap((screen) =>
    alarmReferences(screen.objects).flatMap((reference) => {
      try {
        if (reference.kind === "badge")
          validateAlarmBadgeTarget(reference.object.shape, current);
        else validateAlarmColorTarget({ alarmId: reference.alarmId }, current);
        return [];
      } catch {
        const fallback =
          reference.kind === "badge" ? "警報の小札" : "数値の文字";
        return [
          {
            kind: reference.kind,
            label: `${screen.name}／${reference.object.name ?? fallback}`,
          },
        ];
      }
    }),
  );
  const list = (rows: readonly { label: string }[]) =>
    `${rows
      .slice(0, 5)
      .map((row) => row.label)
      .join("、")}${rows.length > 5 ? " ほか" : ""}`;
  const tables = new Set((next.alarms?.tables ?? []).map(({ id }) => id));
  const lists = next.screens.flatMap((screen) =>
    screen.objects.flatMap(({ shape, name }) => {
      const id = eventListTableId(shape);
      return id === undefined || tables.has(id)
        ? []
        : [{ label: `${screen.name}／${name ?? "警報の一覧"}` }];
    }),
  );
  if (lists.length)
    throw new Error(
      `この表は警報の一覧で使用中です：${list(lists)}。先に一覧を削除するか、一覧の「出す表」を変えてください。`,
    );
  if (broken.some((row) => row.kind === "valueColor"))
    throw new Error(
      `この警報は使用中です：${list(broken)}。先に小札・数値の文字から外すか、指す警報を変えてください。`,
    );
  if (broken.length)
    throw new Error(
      `この警報は警報の小札で使用中です：${list(broken)}。先に小札を削除するか、小札が指す警報を変えてください。`,
    );
}
