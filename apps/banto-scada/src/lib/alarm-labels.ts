import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
import type {
  AlarmAckMode,
  AlarmClass,
  AlarmDefinition,
  AlarmLabelKey,
  AlarmSettings,
  AlarmTable,
} from "./alarms";

// 警報の種別・表・区分の項目の編集（#480 L3、docs/design/runtime/alarm-labels.md §4・§5）。

/** `labels` の、種別のキー。 */
export const ALARM_CLASS_LABEL = "class";
/** 「使わない」ものを含めた種別の上限（schema と同じ）。 */
export const MAX_ALARM_CLASSES = 40;
/** 種別と区分の項目のキー（schema の `alarmKey` と同じ）。 */
export const ALARM_KEY = /^[A-Za-z][A-Za-z0-9_-]{0,31}$/;

/** 種別の標準の ACK。警報の詳細の「ACK の要否」と「自動復旧」を 1 つにしたもの。 */
export const ALARM_CLASS_ACK_MODES: readonly [AlarmAckMode, string][] = [
  ["manual", "必要"],
  ["autoOnReturn", "必要（復帰で自動復旧）"],
  ["none", "不要（無音）"],
  ["noneWithSound", "不要（発生時に一度鳴らす）"],
];

/** 「使わない」にできる項目。 */
export type AlarmLabelTarget = "class" | "labelKey";

export type AlarmLabelEdit =
  | { op: "add-class"; row: AlarmClass }
  | { op: "update-class"; row: AlarmClass }
  /** 種別の重要度と ACK を、その種別の警報に当てる。 */
  | { op: "apply-class"; key: string }
  | { op: "add-label-key"; row: AlarmLabelKey }
  | { op: "update-label-key"; row: AlarmLabelKey }
  /** 「使わない」にし、警報の値と表からも外す。 */
  | { op: "retire"; target: AlarmLabelTarget; key: string }
  | { op: "restore"; target: AlarmLabelTarget; key: string }
  /** 「使わない」項目を完全に消す。 */
  | { op: "delete"; target: AlarmLabelTarget; key: string }
  | { op: "add-table"; row: AlarmTable }
  | { op: "update-table"; row: AlarmTable }
  | { op: "remove-table"; id: string };

const labelOf = (target: AlarmLabelTarget, key: string) =>
  target === "class" ? ALARM_CLASS_LABEL : key;

/** その種別、またはその区分の値を持つ警報か。 */
export function usesAlarmLabel(
  definition: AlarmDefinition,
  target: AlarmLabelTarget,
  key: string,
): boolean {
  const value = definition.labels?.[labelOf(target, key)];
  return target === "class" ? value === key : value !== undefined;
}

/**
 * 種別の標準を当てた警報。重要度は bit の警報だけに当てる（しきい値の警報の重要度は
 * 限界ごとに決める）。同じなら元の定義をそのまま返す。
 */
export function withClassDefaults(
  definition: AlarmDefinition,
  { severity, ackMode }: Pick<AlarmClass, "severity" | "ackMode">,
): AlarmDefinition {
  const bit = definition.source.kind === "bit";
  if (
    (!bit || definition.severity === severity) &&
    (definition.ackMode ?? "manual") === ackMode
  )
    return definition;
  const next = { ...definition };
  if (bit) next.severity = severity;
  // 既定の `manual` は、詳細フォームと同じく欄を持たない。
  if (ackMode === "manual") delete next.ackMode;
  else next.ackMode = ackMode;
  if (ackMode === "none" || ackMode === "noneWithSound")
    delete next.ackOnSilence;
  return next;
}

/** 標準と違う、その種別の警報の数。 */
export const classDefaultsPending = (
  definitions: readonly AlarmDefinition[],
  row: AlarmClass,
): number =>
  definitions.filter(
    (definition) =>
      usesAlarmLabel(definition, "class", row.key) &&
      withClassDefaults(definition, row) !== definition,
  ).length;

/**
 * 帯と件数に出さない警報か（§6.1、N2）。種別の `banner: false` だけでは外さず、
 * 適用中の定義が ACK 不要（無音）で、確認済みで、評価できているときだけ外す。
 * `classes` は、適用中と同じ Project のものを渡す。
 */
export function hiddenFromBanner(
  condition: Pick<
    AlarmConditionState,
    "ackMode" | "labels" | "acked" | "unavailable"
  >,
  classes: readonly AlarmClass[],
): boolean {
  const key = condition.labels?.[ALARM_CLASS_LABEL];
  return (
    key !== undefined &&
    condition.ackMode === "none" &&
    condition.acked &&
    condition.unavailable === null &&
    classes.some((row) => row.key === key && row.banner === false)
  );
}

/**
 * 適用中の定義に種別・区分があるのに、警報サーバーが対応版でない（適用した後に古い版へ
 * 戻された）。対応版は写しに履歴の位置を持つ。
 */
export const alarmLabelsUnsupported = (
  snapshot: AlarmSnapshot | null,
): boolean =>
  !!snapshot?.server &&
  snapshot.server.current &&
  snapshot.server.connectionId !== null &&
  !snapshot.server.history &&
  Object.values(snapshot.engine?.conditions ?? {}).some(
    ({ labels }) => !!labels && Object.keys(labels).length > 0,
  );

/** 使っている区分の項目。 */
export const activeLabelKeys = (
  alarms: Pick<AlarmSettings, "labelKeys"> | undefined,
): AlarmLabelKey[] => (alarms?.labelKeys ?? []).filter((row) => !row.retired);

/** 警報の定義の一覧の絞り込み。キーごとの値で、`null` はその値の無いもの。 */
export type AlarmLabelFilter = Readonly<Record<string, string | null>>;

export const matchesAlarmLabels = (
  { labels }: Pick<AlarmDefinition, "labels">,
  filter: AlarmLabelFilter,
): boolean =>
  Object.entries(filter).every(
    ([key, value]) => (labels?.[key] ?? null) === value,
  );

/** その区分に入っている値（重なりを除き、並べる）。 */
export const alarmLabelValues = (
  definitions: readonly AlarmDefinition[],
  key: string,
): string[] =>
  [...new Set(definitions.flatMap((row) => row.labels?.[key] ?? []))].sort();

/** 同じキー（大文字と小文字だけの違いも同じ）の項目。 */
export const sameAlarmKey = <T extends { key: string }>(
  rows: readonly T[] | undefined,
  key: string,
): T | undefined =>
  rows?.find((row) => row.key.toLowerCase() === key.toLowerCase());

/** 候補の設定だけを変える。重複と参照の検査は `validateAlarms`（parseProject）に任せる。 */
export function applyAlarmLabelEdit(
  alarms: AlarmSettings,
  edit: AlarmLabelEdit,
): void {
  const classes = (alarms.classes ??= []);
  const keys = (alarms.labelKeys ??= []);
  const tables = (alarms.tables ??= []);
  const at = (rows: readonly { key: string }[], key: string) => {
    const index = rows.findIndex((row) => row.key === key);
    if (index < 0) throw new Error("種別・区分の項目が見つかりません");
    return index;
  };
  const tableAt = (id: string) => {
    const index = tables.findIndex((row) => row.id === id);
    if (index < 0) throw new Error("警報の表が見つかりません");
    return index;
  };
  const fresh = (rows: readonly AlarmLabelKey[], key: string) => {
    if (!ALARM_KEY.test(key))
      throw new Error(
        "キーは英字で始め、英数字・_・- で 32 文字までにしてください",
      );
    // 別の意味で使い直すと、古い履歴が新しい名前で出てしまう。
    const old = sameAlarmKey(rows, key);
    if (old)
      throw new Error(
        old.retired
          ? `キー「${old.key}」は、使わない「${old.name}」にあります。その項目を戻してください`
          : `キー「${old.key}」は「${old.name}」で使っています`,
      );
  };
  const setLabels = (
    definition: AlarmDefinition,
    labels: Record<string, string>,
  ) => {
    if (Object.keys(labels).length) definition.labels = labels;
    else delete definition.labels;
  };
  switch (edit.op) {
    case "add-class":
      fresh(classes, edit.row.key);
      if (classes.length >= MAX_ALARM_CLASSES)
        throw new Error(
          `警報の種別は、使わないものを含めて ${MAX_ALARM_CLASSES} 個までです`,
        );
      classes.push(structuredClone(edit.row));
      return;
    case "update-class":
      classes[at(classes, edit.row.key)] = structuredClone(edit.row);
      return;
    case "apply-class": {
      const row = classes[at(classes, edit.key)];
      alarms.definitions = alarms.definitions.map((definition) =>
        usesAlarmLabel(definition, "class", edit.key)
          ? withClassDefaults(definition, row)
          : definition,
      );
      return;
    }
    case "add-label-key":
      fresh(keys, edit.row.key);
      keys.push(structuredClone(edit.row));
      return;
    case "update-label-key":
      keys[at(keys, edit.row.key)] = structuredClone(edit.row);
      return;
    case "retire": {
      const rows = edit.target === "class" ? classes : keys;
      rows[at(rows, edit.key)].retired = true;
      for (const definition of alarms.definitions) {
        if (!usesAlarmLabel(definition, edit.target, edit.key)) continue;
        const { [labelOf(edit.target, edit.key)]: _, ...rest } =
          definition.labels!;
        setLabels(definition, rest);
      }
      if (edit.target === "class")
        for (const table of tables)
          table.classes = table.classes.filter((key) => key !== edit.key);
      return;
    }
    case "restore": {
      const rows = edit.target === "class" ? classes : keys;
      delete rows[at(rows, edit.key)].retired;
      return;
    }
    case "delete": {
      const rows = edit.target === "class" ? classes : keys;
      const index = at(rows, edit.key);
      if (!rows[index].retired)
        throw new Error("先に「使わない」にしてください");
      rows.splice(index, 1);
      return;
    }
    case "add-table":
      tables.push(structuredClone(edit.row));
      return;
    case "update-table":
      tables[tableAt(edit.row.id)] = structuredClone(edit.row);
      return;
    case "remove-table":
      tables.splice(tableAt(edit.id), 1);
      return;
  }
}
