import { leadingChars, uniqueAlarmName } from "./alarms";
import type { Project } from "./project";

/**
 * Project 直下の `automations`（server の自動の処理の定義）の純関数。
 * 仕様: docs/design/runtime/server-automation.md §4.1・§4.2（S10b A1）
 * 形は schema（まだ作らない `recipeWrite` も schema が断る）、
 * 重複・付け先・上限・参照はここと Rust（crates/scada-model/src/automations.rs）の同じ規則・同じ順・同じ文言。
 * 共通の契約: examples/automation-cases.json
 */

export type AutomationTrigger =
  | { kind: "risingEdge" | "fallingEdge" | "valueChanged"; tag: string }
  | { kind: "timer"; periodMs: number }
  | { kind: "timer"; at: string };
export interface AutomationHandshake {
  done: string;
  ng?: string;
  errorCode?: string;
  /** SCADA が `done` の前に書く、済んだバッチの番号。バッチ記録だけ。 */
  doneId?: string;
  requestOffTimeoutMs: number;
}
export type AutomationAction =
  | {
      kind: "write";
      target: string;
      value: { constant: number | boolean } | { tag: string };
    }
  | {
      kind: "showScreen";
      screenId: string;
      terminals: "all" | string[];
      expiresMs?: number;
    }
  | {
      kind: "batchRecord";
      /** Hub の DB Command の名前。版と記録の名前は適用のときに Hub から取る。 */
      command: string;
      /** バッチの識別（番号・文字列）のタグの外部名。 */
      batchId: string;
      /** DB Command の計測値の名前と、そこへ入れるタグ。1〜256 件。 */
      values: { column: string; tag: string }[];
    };
export interface Automation {
  id: string;
  name: string;
  enabled: boolean;
  trigger: AutomationTrigger;
  /** risingEdge のときだけ。 */
  handshake?: AutomationHandshake;
  action: AutomationAction;
  /** 省略で 1 分に {@link DEFAULT_PER_MINUTE} 回。 */
  limit?: { perMinute: number };
}
/** 書込先が処理の合図のタグになっている（処理が処理を呼ぶ）ことの警告。断らない。 */
export interface AutomationWarning {
  /** 書込む側の処理の id。 */
  automationId: string;
  /** 書込先＝合図のタグの外部名。 */
  tag: string;
  /** そのタグを合図にする処理の id（書込む処理と同じこともある）。 */
  triggeredAutomationId: string;
}

export const MAX_AUTOMATIONS = 1000;
export const DEFAULT_PER_MINUTE = 60;
export const DEFAULT_SHOW_SCREEN_EXPIRES_MS = 10_000;

/** 追加の既定値。タグは仮の名前なので無効で作り、直してから有効にしてもらう。 */
export function newAutomation(
  automations: readonly Automation[],
  id: string,
): Automation {
  return {
    id,
    name: uniqueAlarmName(automations, "新しい処理"),
    enabled: false,
    trigger: { kind: "risingEdge", tag: PLACEHOLDER_TRIGGER },
    action: {
      kind: "write",
      target: "TAG.TARGET",
      value: { constant: true },
    },
  };
}
const PLACEHOLDER_TRIGGER = "TAG.TRIGGER";
/** 追加・複製・テンプレートが入れる仮の名前か。 */
export const isPlaceholderTag = (tag: string) =>
  /^TAG\.(?:TRIGGER|TARGET|REQUEST|DONE|DONE_ID|NG|ERROR_CODE|BATCH_ID|VALUE_1)\d*$/.test(
    tag,
  );
/**
 * テンプレート「バッチ記録（ハンドシェイク）」（batch-record-queue 設計 §5.1）。
 * タグと DB Command は仮の名前なので無効で作る。作った後は普通の処理で、
 * テンプレートとのつながりは持たない。
 */
export function newBatchHandshake(
  automations: readonly Automation[],
  id: string,
): Automation {
  return {
    id,
    name: uniqueAlarmName(automations, "バッチ記録"),
    enabled: false,
    trigger: {
      kind: "risingEdge",
      tag: unusedTag(automations, "TAG.REQUEST"),
    },
    handshake: {
      done: unusedTag(automations, "TAG.DONE"),
      ng: unusedTag(automations, "TAG.NG"),
      errorCode: unusedTag(automations, "TAG.ERROR_CODE"),
      doneId: unusedTag(automations, "TAG.DONE_ID"),
      requestOffTimeoutMs: 10_000,
    },
    action: {
      kind: "batchRecord",
      command: "batch_log",
      batchId: "TAG.BATCH_ID",
      values: [{ column: "value_1", tag: "TAG.VALUE_1" }],
    },
  };
}
/** どの処理の合図・ハンドシェイク・書込先にも使われていない仮の名前。 */
function unusedTag(automations: readonly Automation[], base: string): string {
  const used = new Set(
    automations.flatMap((row) => [
      triggerTag(row),
      writeTarget(row),
      ...handshakeTags(row),
    ]),
  );
  let tag = base;
  for (let n = 2; used.has(tag); n++) tag = `${base}${n}`;
  return tag;
}

/**
 * 複製。有効なまま同じ書込みが 2 つ動かないように無効で作る。ハンドシェイクの要求・
 * 応答のタグは 2 つの処理で使えないので、合図を仮の名前に戻してハンドシェイクを外す。
 * バッチ記録はハンドシェイクが要るので、外さずに要求・完了（元にあれば済んだ番号も）を仮の名前にする。
 */
export function duplicateAutomation(
  automations: readonly Automation[],
  source: Automation,
  id: string,
): Automation {
  const copy: Automation = {
    ...structuredClone(source),
    id,
    name: uniqueAlarmName(
      automations,
      `${leadingChars(source.name, 96)} コピー`,
    ),
    enabled: false,
  };
  if (copy.handshake && copy.action.kind === "batchRecord") {
    copy.trigger = {
      kind: "risingEdge",
      tag: unusedTag(automations, "TAG.REQUEST"),
    };
    copy.handshake = {
      done: unusedTag(automations, "TAG.DONE"),
      ...(copy.handshake.doneId === undefined
        ? {}
        : { doneId: unusedTag(automations, "TAG.DONE_ID") }),
      requestOffTimeoutMs: copy.handshake.requestOffTimeoutMs,
    };
  } else if (copy.handshake) {
    delete copy.handshake;
    copy.trigger = { kind: "risingEdge", tag: PLACEHOLDER_TRIGGER };
  }
  return copy;
}

function triggerTag(automation: Automation): string | undefined {
  return "tag" in automation.trigger ? automation.trigger.tag : undefined;
}
function handshakeTags(automation: Automation): string[] {
  const handshake = automation.handshake;
  if (!handshake) return [];
  return [
    triggerTag(automation)!,
    handshake.done,
    ...(handshake.ng === undefined ? [] : [handshake.ng]),
    ...(handshake.errorCode === undefined ? [] : [handshake.errorCode]),
    ...(handshake.doneId === undefined ? [] : [handshake.doneId]),
  ];
}
function batchTags(automation: Automation): string[] {
  const action = automation.action;
  return action.kind === "batchRecord"
    ? [action.batchId, ...action.values.map((value) => value.tag)]
    : [];
}
function writeTarget(automation: Automation): string | undefined {
  return automation.action.kind === "write"
    ? automation.action.target
    : undefined;
}

/** schema の検査の後に呼ぶ（Rust と同じ規則）。違反は最初の 1 件の Error。 */
export function validateAutomations(
  project: Pick<Project, "automations" | "screens">,
): void {
  const automations = project.automations ?? [];
  const screens = new Set(project.screens.map((screen) => screen.id));
  const ids = new Set<string>(),
    names = new Set<string>();
  for (const automation of automations) {
    if (ids.has(automation.id)) throw new Error("処理の id が重複しています");
    ids.add(automation.id);
    if (names.has(automation.name))
      throw new Error("処理の名前が重複しています");
    names.add(automation.name);
    const trigger = automation.trigger;
    if (automation.handshake) {
      if (trigger.kind !== "risingEdge")
        throw new Error(
          "ハンドシェイクは bit の立ち上がりの合図にだけ付けられます",
        );
      const tags = handshakeTags(automation);
      if (new Set(tags).size !== tags.length)
        throw new Error(
          "ハンドシェイクの要求・done・ng・errorCode・doneId は別々のタグにしてください",
        );
    }
    if ("periodMs" in trigger) {
      const perMinute = automation.limit?.perMinute ?? DEFAULT_PER_MINUTE;
      const starts = Math.ceil(60_000 / trigger.periodMs);
      if (starts > perMinute)
        throw new Error(
          `タイマの周期では 1 分に ${starts} 回起動し、上限の ${perMinute} 回を超えます`,
        );
    }
    const action = automation.action;
    if (action.kind === "showScreen" && automation.handshake)
      throw new Error("画面の切替の処理にはハンドシェイクを付けられません");
    const doneId = automation.handshake?.doneId;
    if (doneId !== undefined) {
      if (action.kind !== "batchRecord")
        throw new Error(
          "済んだ番号（doneId）はバッチ記録の処理にだけ付けられます",
        );
      // PLC が自分の書いた番号と比べると、いつも一致してしまう
      if (automations.some((other) => batchTags(other).includes(doneId)))
        throw new Error(
          "済んだ番号（doneId）に、バッチの識別や記録する値のタグは使えません",
        );
    }
    if (action.kind === "showScreen" && !screens.has(action.screenId))
      throw new Error("表示の要求の画面が見つかりません");
    if (action.kind === "batchRecord") {
      if (!automation.handshake)
        throw new Error("バッチ記録の処理にはハンドシェイクが必要です");
      const columns = new Set<string>();
      for (const { column } of action.values) {
        if (columns.has(column))
          throw new Error(`バッチ記録の列が重複しています: ${column}`);
        columns.add(column);
      }
    }
  }
  automations.forEach((automation, index) => {
    const others = automations.filter((_, other) => other !== index);
    if (automation.handshake) {
      const request = triggerTag(automation)!;
      if (others.some((other) => triggerTag(other) === request))
        throw new Error("要求のタグを 2 つの処理が使っています");
      const otherTags = new Set(others.flatMap(handshakeTags));
      if (
        handshakeTags(automation)
          .slice(1)
          .some((tag) => otherTags.has(tag))
      )
        throw new Error(
          "ハンドシェイクの done・ng・errorCode・doneId を処理の間で共有しています",
        );
    }
    const target = writeTarget(automation);
    if (
      target !== undefined &&
      automations.some((other) => handshakeTags(other).includes(target))
    )
      throw new Error(
        "書込先にハンドシェイクの要求・done・ng・errorCode・doneId のタグは使えません",
      );
  });
}

/** 書込先が処理の合図のタグになっている組。書込む処理の順、その中は合図にする処理の順。 */
export function automationWarnings(
  automations: readonly Automation[],
): AutomationWarning[] {
  const out: AutomationWarning[] = [];
  for (const writer of automations) {
    const target = writeTarget(writer);
    if (target === undefined) continue;
    for (const triggered of automations)
      if (triggerTag(triggered) === target)
        out.push({
          automationId: writer.id,
          tag: target,
          triggeredAutomationId: triggered.id,
        });
  }
  return out;
}

/**
 * 済んだ番号（doneId）の無いバッチ記録への警告（batch-done-id 設計 §7 の 2）。断らない。
 * `tags` は Hub のタグ一覧（読めていなければ null）。
 */
export function missingDoneId(
  automation: Automation,
  tags: readonly { externalName: string; type: string }[] | null,
): string | undefined {
  const { action, handshake } = automation;
  if (action.kind !== "batchRecord" || handshake?.doneId !== undefined) return;
  const type = tags?.find((tag) => tag.externalName === action.batchId)?.type;
  return (
    "済んだ番号（doneId）がありません。遅れて届いた完了で、PLC が、まだ控えていないバッチを済みと読み違えることがあります。" +
    (type === undefined || fitsDoneId(type)
      ? ""
      : "付けるには、バッチの識別を 16 bit か 32 bit の整数のタグにします。")
  );
}

const NUMERIC_TYPES = ["i16", "u16", "i32", "u32", "i64", "u64", "f32", "f64"];
const F32_MAX = 3.4028234663852886e38;
/** PLC が途中の値を読まずに比べられる見込みのある型。 */
const DONE_ID_TYPES: readonly string[] = ["i16", "u16", "i32", "u32"];
/** 済んだ番号（doneId）に使える型か。 */
export const fitsDoneId = (type: string) => DONE_ID_TYPES.includes(type);
/** 整数のタグに、正確に読み書きできる範囲。 */
export const INTEGER_RANGES: Readonly<
  Record<string, readonly [number, number]>
> = {
  i16: [-32768, 32767],
  u16: [0, 65535],
  i32: [-2147483648, 2147483647],
  u32: [0, 4294967295],
  // 64 bit の整数のタグへの定数は ±(2^53 − 1) に収める。
  i64: [-Number.MAX_SAFE_INTEGER, Number.MAX_SAFE_INTEGER],
  u64: [0, Number.MAX_SAFE_INTEGER],
};
function constantFits(dataType: string, constant: number | boolean): boolean {
  if (typeof constant === "boolean") return dataType === "bit";
  const range = Object.hasOwn(INTEGER_RANGES, dataType)
    ? INTEGER_RANGES[dataType]
    : undefined;
  if (range)
    return (
      Number.isInteger(constant) && constant >= range[0] && constant <= range[1]
    );
  if (dataType === "f32") return Math.abs(constant) <= F32_MAX;
  return dataType === "f64" && Number.isFinite(constant);
}

/**
 * Hub のカタログ（外部名 → `dataType`。語彙は `bit`・`i16`〜`f64`・`string`）でタグの型を確かめる。
 * カタログに無いタグは断る。`validateAutomations` の後（A2 の適用のとき）に呼ぶ。違反は最初の 1 件の Error。
 */
export function validateAutomationTypes(
  automations: readonly Automation[],
  catalog: ReadonlyMap<string, string>,
): void {
  const lookup = (tag: string): string => {
    const dataType = catalog.get(tag);
    if (dataType === undefined)
      throw new Error(`カタログにタグがありません: ${tag}`);
    return dataType;
  };
  for (const automation of automations) {
    const tag = triggerTag(automation);
    if (tag !== undefined) {
      const dataType = lookup(tag);
      if (automation.trigger.kind === "valueChanged") {
        if (!NUMERIC_TYPES.includes(dataType))
          throw new Error(
            "値の変化の合図には数値型（i16〜f64）のタグを指定してください",
          );
      } else if (dataType !== "bit")
        throw new Error(
          "立ち上がり・立ち下がりの合図には bit 型のタグを指定してください",
        );
    }
    const handshake = automation.handshake;
    if (handshake) {
      for (const result of [handshake.done, handshake.ng])
        if (result !== undefined && lookup(result) !== "bit")
          throw new Error(
            "ハンドシェイクの done・ng には bit 型のタグを指定してください",
          );
      if (
        handshake.errorCode !== undefined &&
        !Object.hasOwn(INTEGER_RANGES, lookup(handshake.errorCode))
      )
        throw new Error(
          "ハンドシェイクの errorCode には整数型（i16〜u64）のタグを指定してください",
        );
    }
    const action = automation.action;
    if (action.kind === "batchRecord") {
      const dataType = lookup(action.batchId);
      if (dataType !== "string" && !Object.hasOwn(INTEGER_RANGES, dataType))
        throw new Error(
          "バッチの識別には整数型（i16〜u64）か文字列のタグを指定してください",
        );
      const doneId = handshake?.doneId;
      if (
        doneId !== undefined &&
        (lookup(doneId) !== dataType || !fitsDoneId(dataType))
      )
        throw new Error(
          "済んだ番号（doneId）には、バッチの識別と同じ型で i16〜u32 のタグを指定してください",
        );
      for (const value of action.values) lookup(value.tag);
    }
    if (action.kind !== "write") continue;
    const targetType = lookup(action.target);
    if ("constant" in action.value) {
      if (!constantFits(targetType, action.value.constant))
        throw new Error("書込みの定数が書込先のタグの型に合いません");
    } else {
      const sourceType = lookup(action.value.tag);
      const same =
        (sourceType === "bit" && targetType === "bit") ||
        (NUMERIC_TYPES.includes(sourceType) &&
          NUMERIC_TYPES.includes(targetType));
      if (!same)
        throw new Error("書込みの元のタグと書込先のタグの型が合いません");
    }
  }
}

/**
 * 編集中の先出しの型の検査。使うタグがすべてカタログにあるときだけ確かめる
 * （カタログに無いタグは、あとで Hub に足すことがあるので編集では断らない。適用で断る）。
 */
export function checkKnownAutomationTypes(
  automation: Automation,
  tags: readonly { externalName: string; type: string }[],
): void {
  const catalog = new Map(tags.map((tag) => [tag.externalName, tag.type]));
  const used = new Set(handshakeTags(automation));
  const trigger = triggerTag(automation);
  if (trigger !== undefined) used.add(trigger);
  const action = automation.action;
  if (action.kind === "write") {
    used.add(action.target);
    if ("tag" in action.value) used.add(action.value.tag);
  }
  if (action.kind === "batchRecord") {
    used.add(action.batchId);
    for (const value of action.values) used.add(value.tag);
  }
  if ([...used].every((tag) => catalog.has(tag)))
    validateAutomationTypes([automation], catalog);
}
