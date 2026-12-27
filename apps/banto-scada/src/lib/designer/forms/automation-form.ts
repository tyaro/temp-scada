import type { EditCommand } from "../../editor";
import {
  checkKnownAutomationTypes,
  type Automation,
  type AutomationHandshake,
  type AutomationTrigger,
} from "../../automations";
import { batchValuesText, hubName, parseBatchValues } from "./batch-values";

type Fields = Pick<FormData, "get">;
const text = (data: Fields, key: string) => String(data.get(key) ?? "").trim();

/** 外部名は前後の空白も名前の一部なので、そのまま保存する（空かどうかだけ trim で見る）。 */
function optionalTag(data: Fields, key: string): string | undefined {
  const tag = String(data.get(key) ?? "");
  return tag.trim() ? tag : undefined;
}
function requiredTag(data: Fields, key: string, label: string): string {
  const tag = optionalTag(data, key);
  if (tag === undefined) throw new Error(`${label}を入力してください`);
  return tag;
}
function integer(
  data: Fields,
  key: string,
  label: string,
  min: number,
  max: number,
): number | undefined {
  const raw = text(data, key);
  if (!raw) return undefined;
  const value = Number(raw);
  if (!Number.isInteger(value) || value < min || value > max)
    throw new Error(`${label}は ${min}〜${max} の整数にしてください`);
  return value;
}
function required(value: number | undefined, label: string): number {
  if (value === undefined) throw new Error(`${label}を入力してください`);
  return value;
}

function triggerOf(data: Fields): AutomationTrigger {
  const kind = text(data, "trigger");
  switch (kind) {
    case "period": {
      const label = "周期（ms）";
      const periodMs = integer(data, "periodMs", label, 100, 86_400_000);
      return { kind: "timer", periodMs: required(periodMs, label) };
    }
    case "daily": {
      const at = text(data, "at");
      if (!/^(?:[01][0-9]|2[0-3]):[0-5][0-9]$/.test(at))
        throw new Error("時刻を 00:00〜23:59 で入力してください");
      return { kind: "timer", at };
    }
    case "fallingEdge":
    case "valueChanged":
    case "risingEdge":
      return { kind, tag: requiredTag(data, "triggerTag", "合図のタグ") };
    default:
      throw new Error("合図を選んでください");
  }
}

function handshakeOf(data: Fields): AutomationHandshake {
  const label = "要求が落ちるのを待つ長さ（ms）";
  const timeout = integer(data, "requestOffTimeoutMs", label, 1000, 3_600_000);
  const ng = optionalTag(data, "ng");
  const errorCode = optionalTag(data, "errorCode");
  return {
    done: requiredTag(data, "done", "完了（done）のタグ"),
    ...(ng === undefined ? {} : { ng }),
    ...(errorCode === undefined ? {} : { errorCode }),
    requestOffTimeoutMs: required(timeout, label),
  };
}

function batchRecordOf(data: Fields, base: Automation): Automation["action"] {
  const raw = String(data.get("batchValues") ?? "");
  const before =
    base.action.kind === "batchRecord" ? base.action.values : undefined;
  return {
    kind: "batchRecord",
    command: hubName(text(data, "command"), "DB Command の名前"),
    batchId: requiredTag(data, "batchId", "バッチの識別のタグ"),
    // 欄で書けないタグの名前（タブを含むなど）も、変えていなければ残す。
    values:
      before && raw === batchValuesText(before)
        ? before
        : parseBatchValues(raw),
  };
}

function actionOf(data: Fields, base: Automation): Automation["action"] {
  const kind = text(data, "action");
  // 画面の切替（D 段）はまだここで作れない。ある定義は、ほかの処理に替えない限りそのまま残す。
  if (base.action.kind === "showScreen" && kind === "showScreen")
    return base.action;
  if (kind === "batchRecord") return batchRecordOf(data, base);
  const target = requiredTag(data, "target", "書込先のタグ");
  const value = (() => {
    switch (text(data, "valueKind")) {
      case "tag":
        return { tag: requiredTag(data, "sourceTag", "元のタグ") };
      case "number": {
        const raw = text(data, "constant");
        const constant = Number(raw);
        if (!raw || !Number.isFinite(constant))
          throw new Error("書く値を数で入力してください");
        return { constant };
      }
      case "off":
        return { constant: false };
      default:
        return { constant: true };
    }
  })();
  return { kind: "write", target, value };
}

/**
 * 詳細フォームの値を定義のコマンドにする。有効は `base` のまま。選んだ合図・処理で
 * 使わない欄（隠れている欄）の値は捨てる。
 */
export function automationFormCommand(
  data: Fields,
  base: Automation,
  tags?: readonly { externalName: string; type: string }[],
): EditCommand {
  const name = text(data, "name");
  if (!name) throw new Error("処理の名前を入力してください");
  const trigger = triggerOf(data);
  const perMinute = integer(data, "perMinute", "1 分の上限（回）", 1, 6000);
  const handshake =
    trigger.kind === "risingEdge" && text(data, "handshake") === "yes";
  // 隠れている欄の誤りより先に、何を選ぶかを言う。
  if (text(data, "action") === "batchRecord" && !handshake)
    throw new Error(
      "バッチ記録では、合図を「bit の立ち上がり」にし、完了を PLC に「返す」にしてください",
    );
  const automation: Automation = {
    id: base.id,
    name,
    enabled: base.enabled,
    trigger,
    ...(handshake ? { handshake: handshakeOf(data) } : {}),
    action: actionOf(data, base),
    ...(perMinute === undefined ? {} : { limit: { perMinute } }),
  };
  if (tags) checkKnownAutomationTypes(automation, tags);
  return { type: "update-automation", automation };
}

/** 詳細フォームの確定値（drafts.track に渡す）。 */
export function automationFormValues(
  automation: Automation,
): Record<string, string> {
  const { trigger, handshake, action, limit } = automation;
  const value = action.kind === "write" ? action.value : undefined;
  const constant = value && "constant" in value ? value.constant : undefined;
  return {
    name: automation.name,
    trigger:
      trigger.kind !== "timer"
        ? trigger.kind
        : "at" in trigger
          ? "daily"
          : "period",
    triggerTag: "tag" in trigger ? trigger.tag : "",
    periodMs: "periodMs" in trigger ? String(trigger.periodMs) : "",
    at: "at" in trigger ? trigger.at : "",
    handshake: handshake ? "yes" : "no",
    done: handshake?.done ?? "",
    ng: handshake?.ng ?? "",
    errorCode: handshake?.errorCode ?? "",
    requestOffTimeoutMs: String(handshake?.requestOffTimeoutMs ?? 10_000),
    action: action.kind,
    target: action.kind === "write" ? action.target : "",
    valueKind:
      value && "tag" in value
        ? "tag"
        : typeof constant === "number"
          ? "number"
          : constant === false
            ? "off"
            : "on",
    constant: typeof constant === "number" ? String(constant) : "",
    command: action.kind === "batchRecord" ? action.command : "",
    batchId: action.kind === "batchRecord" ? action.batchId : "",
    batchValues:
      action.kind === "batchRecord" ? batchValuesText(action.values) : "",
    sourceTag: value && "tag" in value ? value.tag : "",
    perMinute: limit ? String(limit.perMinute) : "",
  };
}
