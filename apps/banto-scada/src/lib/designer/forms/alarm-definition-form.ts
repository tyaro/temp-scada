import type { EditCommand } from "../../editor";
import {
  ALARM_LIMIT_KEYS,
  MAX_ALARM_DELAY_MS,
  validateAlarmTagType,
  type AlarmAckMode,
  type AlarmDefinition,
  type AlarmLimit,
  type AlarmSeverity,
} from "../../alarms";

type Locale = "ja" | "en";
type Fields = Pick<FormData, "get">;
const text = (data: Fields, key: string) => String(data.get(key) ?? "").trim();

/** 訳の欄。空なら訳を持たない。元の文言が無ければ訳だけは残せない。 */
function translated(
  data: Fields,
  key: string,
  locale: Locale,
  original: string,
  label: string,
) {
  const value = text(data, key);
  if (!value) return undefined;
  if (!original)
    throw new Error(`${label}の訳を付けるには、元の${label}も入力してください`);
  return { [locale]: value };
}

function number(data: Fields, key: string, label: string) {
  const raw = text(data, key);
  if (!raw) return undefined;
  const value = Number(raw);
  if (!Number.isFinite(value))
    throw new Error(`${label}は数で入力してください`);
  return value;
}
function delay(data: Fields, key: string, label: string) {
  const value = number(data, key, label);
  if (
    value !== undefined &&
    (!Number.isInteger(value) || value < 0 || value > MAX_ALARM_DELAY_MS)
  )
    throw new Error(
      `${label}は 0〜${MAX_ALARM_DELAY_MS} ms の整数にしてください`,
    );
  return value;
}

/** 種別と区分の欄。空なら値を持たない。欄が無い（送られない）ものは今の値のまま。 */
function labelValues(
  data: Fields,
  current: Record<string, string> | undefined,
  labelKeys: readonly string[],
) {
  const labels = { ...current };
  for (const key of ["class", ...labelKeys]) {
    if (data.get(`labels.${key}`) === null) continue;
    const value = text(data, `labels.${key}`);
    if (value) labels[key] = value;
    else delete labels[key];
  }
  return labels;
}

/** 詳細フォームの値を、検査を通る形の定義のコマンドにする。種類と有効は `base` のまま。 */
export function alarmDefinitionFormCommand(
  data: Fields,
  base: AlarmDefinition,
  tags?: readonly { externalName: string; type: string }[],
  /** 訳の言語（Project の既定でない側）。 */
  locale: Locale = "en",
  /** 使っている区分の項目のキー。 */
  labelKeys: readonly string[] = [],
): EditCommand {
  const name = text(data, "name");
  if (!name) throw new Error("警報の名前を入力してください");
  const nameTranslations = translated(
    data,
    "translatedName",
    locale,
    name,
    "名前",
  );
  // タグの外部名は前後の空白も名前の一部なので、そのまま保存する（空かどうかだけ trim で見る）。
  const tag = String(data.get("tag") ?? "");
  if (!tag.trim()) throw new Error("タグの外部名を入力してください");
  const definition: AlarmDefinition = {
    id: base.id,
    name,
    ...(nameTranslations ? { nameTranslations } : {}),
    enabled: base.enabled,
    source:
      base.source.kind === "bit"
        ? { kind: "bit", tag, activeWhen: text(data, "activeWhen") !== "false" }
        : { kind: "threshold", tag, limits: {} },
  };
  if (definition.source.kind === "threshold") {
    for (const key of ALARM_LIMIT_KEYS) {
      const value = number(data, `${key}.value`, `${key.toUpperCase()} の値`);
      if (value === undefined) continue;
      const limit: AlarmLimit = {
        value,
        severity: (text(data, `${key}.severity`) || "medium") as AlarmSeverity,
      };
      const message = text(data, `${key}.message`);
      if (message) limit.message = message;
      const translations = translated(
        data,
        `${key}.translatedMessage`,
        locale,
        message,
        `${key.toUpperCase()} のメッセージ`,
      );
      if (translations) limit.messageTranslations = translations;
      definition.source.limits[key] = limit;
    }
    if (!Object.keys(definition.source.limits).length)
      throw new Error("限界（HH／H／L／LL）を 1 つ以上入力してください");
    const deadband = number(data, "deadband", "deadband");
    if (deadband !== undefined) definition.source.deadband = deadband;
  } else {
    definition.severity = (text(data, "severity") || "high") as AlarmSeverity;
    const message = text(data, "message");
    if (message) definition.message = message;
    const translations = translated(
      data,
      "translatedMessage",
      locale,
      message,
      "メッセージ",
    );
    if (translations) definition.messageTranslations = translations;
  }
  const onDelayMs = delay(data, "onDelayMs", "発生の遅延");
  if (onDelayMs !== undefined) definition.onDelayMs = onDelayMs;
  const offDelayMs = delay(data, "offDelayMs", "復帰の遅延");
  if (offDelayMs !== undefined) definition.offDelayMs = offDelayMs;
  const ackMode = text(data, "ackMode") as AlarmAckMode;
  if (ackMode === "none" || ackMode === "noneWithSound") {
    definition.ackMode = ackMode;
  } else {
    if (text(data, "autoReturn") === "yes") definition.ackMode = "autoOnReturn";
    if (text(data, "ackOnSilence") === "yes") definition.ackOnSilence = true;
  }
  const labels = labelValues(data, base.labels, labelKeys);
  if (Object.keys(labels).length) definition.labels = labels;
  if (tags) validateAlarmTagType(definition, tags);
  return { type: "update-alarm-definition", definition };
}

const only = (translations?: Partial<Record<Locale, string>>) =>
  Object.values(translations ?? {})[0] ?? "";

/** 詳細フォームの確定値（drafts.track に渡す）。 */
export function alarmDefinitionFormValues(
  definition: AlarmDefinition,
  /** 使っている区分の項目のキー。 */
  labelKeys: readonly string[] = [],
): Record<string, string> {
  const values: Record<string, string> = {
    name: definition.name,
    translatedName: only(definition.nameTranslations),
    tag: definition.source.tag,
    onDelayMs: definition.onDelayMs?.toString() ?? "",
    offDelayMs: definition.offDelayMs?.toString() ?? "",
    ackMode:
      definition.ackMode === "autoOnReturn"
        ? "manual"
        : (definition.ackMode ?? "manual"),
    autoReturn: definition.ackMode === "autoOnReturn" ? "yes" : "no",
    ackOnSilence: definition.ackOnSilence ? "yes" : "no",
  };
  for (const key of ["class", ...labelKeys])
    values[`labels.${key}`] = definition.labels?.[key] ?? "";
  if (definition.source.kind === "threshold") {
    for (const key of ALARM_LIMIT_KEYS) {
      const limit = definition.source.limits[key];
      values[`${key}.value`] = limit?.value.toString() ?? "";
      values[`${key}.severity`] = limit?.severity ?? "medium";
      values[`${key}.message`] = limit?.message ?? "";
      values[`${key}.translatedMessage`] = only(limit?.messageTranslations);
    }
    values.deadband = definition.source.deadband?.toString() ?? "";
  } else {
    values.activeWhen = String(definition.source.activeWhen);
    values.severity = definition.severity ?? "high";
    values.message = definition.message ?? "";
    values.translatedMessage = only(definition.messageTranslations);
  }
  return values;
}
