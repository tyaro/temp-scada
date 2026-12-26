import type { Project, ProjectTranslations } from "./project";

/**
 * 警報の定義（Project 直下の `alarms`）の純関数。仕様: docs/design/runtime/alarm-stage3-design.md §3
 * 形は schema、限界の順序・deadband・重複はここと Rust（crates/scada-model/src/alarms.rs）の同じ規則。
 * タグの型はタグ一覧があるときだけ（編集のとき）確かめる。
 */

export type AlarmSeverity = "high" | "medium" | "low";
export type AlarmAckMode = "manual" | "autoOnReturn" | "none" | "noneWithSound";
export const ALARM_LIMIT_KEYS = ["hh", "h", "l", "ll"] as const;
export type AlarmLimitKey = (typeof ALARM_LIMIT_KEYS)[number];
export interface AlarmLimit {
  value: number;
  severity: AlarmSeverity;
  message?: string;
  messageTranslations?: ProjectTranslations;
}
export type AlarmSource =
  | {
      kind: "threshold";
      tag: string;
      limits: Partial<Record<AlarmLimitKey, AlarmLimit>>;
      deadband?: number;
    }
  | { kind: "bit"; tag: string; activeWhen: boolean };
export interface AlarmDefinition {
  id: string;
  name: string;
  /** 訳は警報サーバーへ送らない。仕様: docs/design/runtime/alarm-translation.md */
  nameTranslations?: ProjectTranslations;
  enabled: boolean;
  source: AlarmSource;
  /** bit の定義だけ。しきい値は限界ごとに持つ。 */
  severity?: AlarmSeverity;
  message?: string;
  messageTranslations?: ProjectTranslations;
  onDelayMs?: number;
  offDelayMs?: number;
  ackMode?: AlarmAckMode;
  ackOnSilence?: boolean;
  /** 種別（キー `class`）と区分の値。仕様: docs/design/runtime/alarm-labels.md §4 */
  labels?: Record<string, string>;
}
/** 種別。`severity` と `ackMode` は、選んだときに警報へ入れる初めの値。 */
export interface AlarmClass {
  /** 履歴に残るので、後から変えない。 */
  key: string;
  name: string;
  nameTranslations?: ProjectTranslations;
  severity: AlarmSeverity;
  ackMode: AlarmAckMode;
  /** false なら帯と件数に出さない。 */
  banner?: boolean;
  /** 使わない。定義と表からは指せない。 */
  retired?: boolean;
}
/** 一覧の表。`current` は今出ているもの、`events` は起きた順。 */
export interface AlarmTable {
  id: string;
  name: string;
  nameTranslations?: ProjectTranslations;
  classes: string[];
  view: "current" | "events";
}
/** 区分の項目。 */
export interface AlarmLabelKey {
  key: string;
  name: string;
  nameTranslations?: ProjectTranslations;
  retired?: boolean;
}
export interface AlarmSettings {
  blinkUnacked?: boolean;
  definitions: AlarmDefinition[];
  classes?: AlarmClass[];
  tables?: AlarmTable[];
  labelKeys?: AlarmLabelKey[];
}

/** 使っている区分の項目の上限。種別と合わせて、警報サーバーが受ける 16 個。 */
export const MAX_ACTIVE_ALARM_LABEL_KEYS = 15;

/** `scada-alarm` の `MAX_DELAY_MS` と同じ。 */
export const MAX_ALARM_DELAY_MS = 600_000;
export const MAX_ALARM_DEFINITIONS = 1000;
export const ALARM_SEVERITIES: readonly [AlarmSeverity, string][] = [
  ["high", "高"],
  ["medium", "中"],
  ["low", "低"],
];
export const ALARM_ACK_MODES: readonly [AlarmAckMode, string][] = [
  ["manual", "必要"],
  ["none", "不要（無音）"],
  ["noneWithSound", "不要（発生時に一度鳴らす）"],
];
const NUMERIC_TYPES = ["i16", "u16", "i32", "u32", "f32", "i64", "u64", "f64"];

/** 定義・種別・表・区分が空で点滅も既定なら undefined（`alarms` ごと保存しない）。 */
export function normalizeAlarms(
  alarms: AlarmSettings | undefined,
): AlarmSettings | undefined {
  if (!alarms) return undefined;
  const out: AlarmSettings = { definitions: alarms.definitions };
  if (alarms.blinkUnacked) out.blinkUnacked = true;
  if (alarms.classes?.length) out.classes = alarms.classes;
  if (alarms.tables?.length) out.tables = alarms.tables;
  if (alarms.labelKeys?.length) out.labelKeys = alarms.labelKeys;
  return out.definitions.length || Object.keys(out).length > 1
    ? out
    : undefined;
}

/** 構造と値の検査（Rust と同じ規則）。違反は Error。 */
export function validateAlarms(alarms: AlarmSettings | undefined): void {
  if (!alarms) return;
  validateLabels(alarms);
  const ids = new Set<string>(),
    names = new Set<string>();
  for (const definition of alarms.definitions) {
    if (ids.has(definition.id))
      throw new Error("警報の定義の id が重複しています");
    ids.add(definition.id);
    if (names.has(definition.name))
      throw new Error("警報の名前が重複しています");
    names.add(definition.name);
    if (definition.source.kind === "threshold")
      validateLimits(definition.source);
  }
}

function unique(values: readonly string[], what: string) {
  const seen = new Set<string>();
  for (const value of values) {
    if (seen.has(value)) throw new Error(`${what}が重複しています`);
    seen.add(value);
  }
}

/** 種別・表・区分の項目と、定義の `labels`。キーは大文字と小文字だけの違いも重複とする。 */
function validateLabels({
  classes = [],
  tables = [],
  labelKeys = [],
  definitions,
}: AlarmSettings) {
  const lower = (rows: readonly { key: string }[]) =>
    rows.map(({ key }) => key.toLowerCase());
  const names = (rows: readonly { name: string }[]) =>
    rows.map(({ name }) => name);
  unique(lower(classes), "警報の種別のキー");
  unique(names(classes), "警報の種別の名前");
  unique(lower(labelKeys), "警報の区分のキー");
  unique(names(labelKeys), "警報の区分の名前");
  unique(
    tables.map(({ id }) => id),
    "警報の表の id",
  );
  unique(names(tables), "警報の表の名前");
  if (lower(labelKeys).includes("class"))
    throw new Error(
      "「class」は警報の種別のキーなので、区分のキーには使えません",
    );
  const active = (rows: readonly { key: string; retired?: boolean }[]) =>
    new Set(rows.filter((row) => !row.retired).map(({ key }) => key));
  const usedClasses = active(classes),
    usedKeys = active(labelKeys);
  if (usedKeys.size > MAX_ACTIVE_ALARM_LABEL_KEYS)
    throw new Error(
      `警報の区分の項目は ${MAX_ACTIVE_ALARM_LABEL_KEYS} 個までです（「使わない」ものを除く）`,
    );
  const knownClass = (key: string) => {
    if (!usedClasses.has(key))
      throw new Error(`警報の種別「${key}」がないか、使わない種別です`);
  };
  tables.forEach((table) => table.classes.forEach(knownClass));
  for (const { labels } of definitions)
    for (const [key, value] of Object.entries(labels ?? {})) {
      if (key === "class") knownClass(value);
      else if (!usedKeys.has(key))
        throw new Error(`警報の区分「${key}」がないか、使わない区分です`);
    }
}

function validateLimits(source: Extract<AlarmSource, { kind: "threshold" }>) {
  const [hh, h, l, ll] = ALARM_LIMIT_KEYS.map(
    (key) => source.limits[key]?.value,
  );
  if ([hh, h, l, ll].some((v) => v !== undefined && !Number.isFinite(v)))
    throw new Error("警報の限界の値は有限の数にしてください");
  // i64・u64 のタグでも限界が丸められずに保存・比較されるよう、±(2^53 − 1) に収める。
  if (
    [hh, h, l, ll].some(
      (v) => v !== undefined && Math.abs(v) > Number.MAX_SAFE_INTEGER,
    )
  )
    throw new Error(
      `警報の限界の値は ±${Number.MAX_SAFE_INTEGER} の範囲にしてください`,
    );
  const upper = h ?? hh,
    lower = l ?? ll;
  if (
    (hh !== undefined && h !== undefined && hh < h) ||
    (l !== undefined && ll !== undefined && l < ll) ||
    (upper !== undefined && lower !== undefined && upper <= lower)
  )
    throw new Error("警報の限界は HH ≥ H > L ≥ LL の順にしてください");
  if (
    source.deadband !== undefined &&
    upper !== undefined &&
    lower !== undefined &&
    source.deadband >= upper - lower
  )
    throw new Error(
      "警報の deadband は上の限界と下の限界の差より小さくしてください",
    );
}

/** タグ一覧があるときだけの型の検査。一覧に無いタグは確かめない。 */
export function validateAlarmTagType(
  definition: AlarmDefinition,
  tags: readonly { externalName: string; type: string }[],
): void {
  const tag = tags.find((row) => row.externalName === definition.source.tag);
  if (!tag) return;
  if (definition.source.kind === "bit" && tag.type !== "bit")
    throw new Error("bit の警報には bit 型のタグを指定してください");
  if (
    definition.source.kind === "threshold" &&
    !NUMERIC_TYPES.includes(tag.type)
  )
    throw new Error(
      "しきい値の警報には数値型（i16〜f64）のタグを指定してください",
    );
}

/** 重ならない名前。`base` が空いていればそのまま、使われていれば番号を足す。 */
/**
 * 先頭から `count` 文字（コードポイント）を取る。schema の maxLength と同じ数え方で、
 * サロゲートペアの途中で切らない。
 */
export function leadingChars(text: string, count: number): string {
  return Array.from(text).slice(0, count).join("");
}

export function uniqueAlarmName(
  definitions: readonly { readonly name: string }[],
  base: string,
): string {
  const used = new Set(definitions.map((row) => row.name));
  if (!used.has(base)) return base;
  for (let n = 2; ; n++) {
    const name = `${leadingChars(base, 100 - String(n).length - 1)} ${n}`;
    if (!used.has(name)) return name;
  }
}

/** 定義（限界の行を含む）が訳を持つか。 */
export function hasAlarmTranslation(definition: AlarmDefinition): boolean {
  return !!(
    definition.nameTranslations ||
    definition.messageTranslations ||
    (definition.source.kind === "threshold" &&
      Object.values(definition.source.limits).some(
        (limit) => limit.messageTranslations,
      ))
  );
}

/** 追加の既定値。しきい値は H だけ、bit は ON で発生。 */
export function newAlarmDefinition(
  project: Pick<Project, "alarms">,
  kind: AlarmSource["kind"],
  id: string,
): AlarmDefinition {
  const definitions = project.alarms?.definitions ?? [];
  const name = uniqueAlarmName(definitions, "新しい警報");
  return kind === "threshold"
    ? {
        id,
        name,
        enabled: true,
        source: {
          kind,
          tag: "TAG.NAME",
          limits: { h: { value: 100, severity: "medium" } },
        },
      }
    : {
        id,
        name,
        enabled: true,
        source: { kind, tag: "TAG.NAME", activeWhen: true },
        severity: "high",
      };
}
