/**
 * 段階3の運転操作（docs/design/runtime/operation-stage3-design.md）の、
 * Runtime の小窓が使う純関数。書込みの可否と値の解決は host
 * （crates/scada-host/src/operation_write）が決める。ここはその規則を写し、
 * 送る前に同じ結果を画面に出すためだけに使う。
 */
import type { EquipmentSlot, SlotType } from "./equipment";
import type { DisplayLocale } from "./localization.svelte";
import type { Project } from "./project";
import type { SlotPresentation } from "./slot-presentation";
import { tagSummary, type EquipmentTag } from "./tagout";
import type { ReadHub } from "./read-presentation";

/** 入力の文字列の上限（host `MAX_INPUT_CHARS`）。超えたら `invalid_request`。 */
export const MAX_INPUT_CHARS = 128;

export interface OperationButton {
  index: number;
  label: string;
  value: boolean | number;
}
/** 小窓の操作の行（§8）。`write` を持つ slot ごとに 1 行。 */
export interface OperationRow {
  slotName: string;
  slotType: SlotType;
  label: string;
  buttons: OperationButton[];
  /** `step` は増減（F1b-2）の刻みと桁（`scale.decimals`）。刻みが無ければ省く。 */
  input: {
    min: number;
    max: number;
    step?: { size: number; decimals: number };
  } | null;
  /** 書ける条件（`write.when`、#311 F4a）。無ければ null。 */
  when: OperationWhen | null;
}

/**
 * 行の書ける条件。条件の slot の値が Good で `values` に含まれるときだけ書ける。
 * `text` は満たさないときに出す理由（例:「モードが自動・カスケードのときだけ書けます」）。
 */
export interface OperationWhen {
  slotName: string;
  slotType: SlotType;
  values: (number | boolean)[];
  text: string;
}

/** 条件の slot の表示名（項目の表示名、操作の見出し、slot 名の順）。 */
function slotTitle(slot: EquipmentSlot): string {
  return slot.label ?? slot.write?.label ?? slot.name;
}

/** 条件の値の文。state は `stateDisplay`（値で照合）の文字、bool は真偽の表示の文字。 */
function conditionValueText(slot: EquipmentSlot, value: number | boolean) {
  if (typeof value === "boolean")
    return (
      slot.boolDisplay?.[value ? "true" : "false"].text ??
      (value ? "ON" : "OFF")
    );
  const row =
    slot.stateDisplay?.source === "value"
      ? slot.stateDisplay.rows.find((item) => item.match === value)
      : undefined;
  return row?.text ?? String(value);
}

/** slot の `write.when` を行の条件にする。条件の slot が無ければ書けない条件として残す。 */
function operationWhen(
  slot: EquipmentSlot,
  slots: readonly EquipmentSlot[],
): OperationWhen | null {
  const when = slot.write?.when;
  if (!when) return null;
  const target = slots.find(
    (other) => other.name === when.slot && other.name !== slot.name,
  );
  if (!target)
    return {
      slotName: when.slot,
      slotType: "state",
      values: [],
      text: `書ける条件の項目（${when.slot}）が見つかりません`,
    };
  const texts = when.values.map((value) => conditionValueText(target, value));
  return {
    slotName: target.name,
    slotType: target.type,
    values: [...when.values],
    text: `${slotTitle(target)}が${texts.join("・")}のときだけ書けます`,
  };
}

/**
 * 書ける条件を満たすか（host `condition_holds` と同じ規則）。条件の slot の
 * 値が Good で、型が合い、`values` に含まれるときだけ true。
 */
export function writeConditionMet(
  when: OperationWhen,
  display: SlotPresentation,
): boolean {
  if (display.state !== "good") return false;
  const value = display.value;
  if (when.slotType === "bool")
    return value.type === "bool" && when.values.includes(value.value);
  if (when.slotType === "state")
    return value.type === "number" && when.values.includes(value.value);
  return false;
}

/** 機器の操作の行を、機器種別の slot の順に返す。機器・種別が無ければ空。 */
export function operationRows(
  project: Project,
  equipmentId: string,
): OperationRow[] {
  const equipment = project.equipment?.find((item) => item.id === equipmentId);
  const type = equipment
    ? project.equipmentTypes?.find((item) => item.id === equipment.typeId)
    : undefined;
  const slots = type?.slots ?? [];
  return slots.flatMap((slot) =>
    slot.write
      ? [
          {
            slotName: slot.name,
            slotType: slot.type,
            label: slot.write.label,
            buttons: (slot.write.buttons ?? []).map((button, index) => ({
              index,
              label: button.label,
              value: button.value,
            })),
            input: slot.write.input
              ? {
                  min: slot.write.input.min,
                  max: slot.write.input.max,
                  // step を持つ slot は scale.decimals を必ず持つ（設定時の検査）。
                  ...(slot.write.input.step !== undefined &&
                  slot.scale?.decimals !== undefined
                    ? {
                        step: {
                          size: slot.write.input.step,
                          decimals: slot.scale.decimals,
                        },
                      }
                    : {}),
                }
              : null,
            when: operationWhen(slot, slots),
          },
        ]
      : [],
  );
}

/**
 * 入力の小数桁の上限（host `slot_decimals`）。押した配置の Symbol の中で、
 * その slot を `slotBinding` で表示する文字・表のセルの `format.decimals`
 * の最大。表示が無ければ null（桁を制限しない）。
 */
export function inputDecimals(
  project: Project,
  screenId: string,
  objectId: string,
  slotName: string,
  cell?: { row: number; column: number },
): number | null {
  const placement = project.screens
    .find((screen) => screen.id === screenId)
    ?.objects.find((object) => object.id === objectId);
  // 画面直下の表のセル（#312 W3b）: 種別の slot の `scale.decimals`、無ければ
  // そのセルの `format.decimals`（host `cell_decimals`）。
  if (placement?.shape.type === "table") {
    const found = cell
      ? placement.shape.cells[cell.row]?.[cell.column]
      : undefined;
    const ref = found?.equipmentSlot;
    if (!ref || ref.slotName !== slotName) return null;
    const equipment = project.equipment?.find(
      (item) => item.id === ref.equipmentId,
    );
    const scale = project.equipmentTypes
      ?.find((type) => type.id === equipment?.typeId)
      ?.slots.find((slot) => slot.name === slotName)?.scale?.decimals;
    return scale ?? found?.format?.decimals ?? null;
  }
  if (placement?.shape.type !== "symbol") return null;
  // `scale.decimals` を持つ slot は、それが入力の桁の上限（host `scale_decimals`）。
  const equipmentId = placement.shape.equipmentId;
  const equipment = equipmentId
    ? project.equipment?.find((item) => item.id === equipmentId)
    : undefined;
  const scaleDecimals = project.equipmentTypes
    ?.find((type) => type.id === equipment?.typeId)
    ?.slots.find((slot) => slot.name === slotName)?.scale?.decimals;
  if (scaleDecimals !== undefined) return scaleDecimals;
  const symbolId = placement.shape.symbolId;
  const symbol = project.symbols.find((item) => item.id === symbolId);
  return symbol ? collectDecimals(symbol.objects, slotName, null) : null;
}

const U32_MAX = 4294967295;
function collectDecimals(
  value: unknown,
  slotName: string,
  found: number | null,
): number | null {
  if (Array.isArray(value))
    return value.reduce<number | null>(
      (acc, child) => collectDecimals(child, slotName, acc),
      found,
    );
  if (value === null || typeof value !== "object") return found;
  const map = value as Record<string, unknown>;
  const binding = map.slotBinding as { slotName?: unknown } | undefined;
  if (binding?.slotName === slotName) {
    const decimals = (map.format as { decimals?: unknown } | undefined)
      ?.decimals;
    if (
      typeof decimals === "number" &&
      Number.isInteger(decimals) &&
      decimals >= 0 &&
      decimals <= U32_MAX
    )
      found = found === null ? decimals : Math.max(found, decimals);
  }
  for (const child of Object.values(map))
    found = collectDecimals(child, slotName, found);
  return found;
}

export type OperationInputResult =
  | { ok: true; value: number; fractional: boolean }
  | { ok: false; reason: "invalid_value" | "out_of_range" | "invalid_request" };

const DECIMAL = /^-?([0-9]+)(?:\.([0-9]+))?$/;
/**
 * 入力の検査（host `check_shape` の文字数・`resolve` の入力・`parse_input`）。
 * 半角の 10 進（任意の `-`、整数部、任意の `.` と小数部）だけを受け、
 * `decimals` を超える小数桁は丸めずに `invalid_value`。`fractional` は
 * 入力のままの小数部に 0 でない桁があるか（整数タグは `type_mismatch`）。
 * 共通ケース: examples/operation-input-cases.json
 */
export function parseOperationInput(
  text: string,
  slotType: SlotType,
  decimals: number | null,
  range: { min: number; max: number } | null,
): OperationInputResult {
  if ([...text].length > MAX_INPUT_CHARS)
    return { ok: false, reason: "invalid_request" };
  if (slotType !== "number" || !range)
    return { ok: false, reason: "invalid_value" };
  const match = DECIMAL.exec(text);
  if (!match) return { ok: false, reason: "invalid_value" };
  const fraction = match[2] ?? "";
  if (decimals !== null && fraction.length > decimals)
    return { ok: false, reason: "invalid_value" };
  const value = Number(text);
  if (!Number.isFinite(value) || value < range.min || value > range.max)
    return { ok: false, reason: "out_of_range" };
  return {
    ok: true,
    value,
    fractional: /[1-9]/.test(fraction) || !Number.isInteger(value),
  };
}

/**
 * 操作の行の入力の検査（小窓の行・チューニングの表のセル・画面の上の入力の
 * 小窓が同じものを使う）。小数桁は押した配置の表示で決める（配置なしは制限
 * しない）。誤りは理由のコード。
 */
export function checkOperationInput(
  project: Project,
  placement: {
    screenId: string;
    objectId: string;
    cell?: { row: number; column: number };
  } | null,
  row: Pick<OperationRow, "slotName" | "slotType" | "input">,
  text: string,
): OperationInputResult {
  const decimals = placement
    ? inputDecimals(
        project,
        placement.screenId,
        placement.objectId,
        row.slotName,
        placement.cell,
      )
    : null;
  return parseOperationInput(text, row.slotType, decimals, row.input);
}

/** モードの行: ボタンを持つ bool・state slot（選択中の見た目を出す行）。 */
export function isModeRow(row: OperationRow): boolean {
  return (
    row.buttons.length > 0 &&
    (row.slotType === "bool" || row.slotType === "state")
  );
}

/**
 * モードの強調（F1b-2）: モードの行で、今の値が Good で、値が一致するボタンの番号。
 * Good でない・一致しないときは null（どれも強調しない）。
 */
export function selectedButtonIndex(
  row: OperationRow,
  display: SlotPresentation,
): number | null {
  if (!isModeRow(row) || display.state !== "good") return null;
  return (
    row.buttons.find((button) => button.value === display.value.value)?.index ??
    null
  );
}

export type OperationStepResult =
  | { ok: true; text: string }
  | {
      ok: false;
      reason: "invalid_value" | "out_of_range" | "invalid_request" | "no_value";
    };

/**
 * 増減（docs/design/runtime/instrument-faceplate.md「増減の桁の契約」）。
 * 入力欄が空でなければ `parseOperationInput` で読み（誤りはその理由を返す）、
 * 空なら今の Good の値を `decimals` 桁へ四捨五入（0 から遠い方へ）した
 * ものを起点にする（無ければ `no_value`）。10^−decimals を 1 とする整数で
 * 起点 ± 刻みを下限〜上限に収め、`decimals` 桁の固定の表記で返す。
 * 共通ケース: examples/operation-input-cases.json の `steps`。
 */
export function stepOperationInput(
  text: string,
  current: number | null,
  direction: 1 | -1,
  input: { min: number; max: number; step: { size: number; decimals: number } },
): OperationStepResult {
  const { decimals, size } = input.step;
  // 整数の単位は bigint で持つ。上下限・刻みは設定時の検査で 2^53 未満だが、
  // 入力欄が空のときの起点（Good の値）は範囲の外で 2^53 を超えうる。
  let origin: bigint;
  if (text === "") {
    if (current === null || !Number.isFinite(current))
      return { ok: false, reason: "no_value" };
    origin = decimalUnits(current, decimals);
  } else {
    const parsed = parseOperationInput(text, "number", decimals, input);
    if (!parsed.ok) return parsed;
    // 打った数字から直接（Number を通すと 2^53 の近くで隣の値へ丸まる）。
    const [, integer, fraction = ""] = DECIMAL.exec(text)!;
    const units = BigInt(integer + fraction.padEnd(decimals, "0"));
    origin = text.startsWith("-") ? -units : units;
  }
  const min = decimalUnits(input.min, decimals);
  const max = decimalUnits(input.max, decimals);
  const stepped = origin + BigInt(direction) * decimalUnits(size, decimals);
  const units = stepped < min ? min : stepped > max ? max : stepped;
  return { ok: true, text: fixedText(units, decimals) };
}

/**
 * 小数部が `decimals` 桁以下の数を、10^−decimals を 1 とする整数へ。
 * `n × 10^decimals` の浮動の掛け算は 2^53 の近くで隣の整数へ丸まる
 * （例: 4503599627.000011 × 10^6）ので、最短の 10 進表記の数字を並べ直す。
 * 桁が `decimals` を超える数（空の入力欄の起点の Good の値）は、同じ表記の
 * `decimals` 桁目の次の数字で四捨五入する（0 から遠い方へ。1.005 は 1.01）。
 */
function decimalUnits(n: number, decimals: number): bigint {
  const [integer, fraction = ""] = plainDecimal(Math.abs(n)).split(".");
  const units =
    BigInt(integer + fraction.slice(0, decimals).padEnd(decimals, "0")) +
    (fraction.length > decimals && fraction[decimals] >= "5" ? 1n : 0n);
  return n < 0 ? -units : units;
}

/** 正の有限の数の最短の 10 進表記を、指数表記を展開して返す。 */
function plainDecimal(n: number): string {
  const text = String(n);
  const match = /^(\d)(?:\.(\d+))?e([+-]\d+)$/.exec(text);
  if (!match) return text;
  const digits = match[1] + (match[2] ?? "");
  const point = 1 + Number(match[3]);
  if (point <= 0) return `0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return digits + "0".repeat(point - digits.length);
  return `${digits.slice(0, point)}.${digits.slice(point)}`;
}

/** 整数 `units`（10^−decimals を 1）を固定の小数表記へ。負の 0 は `0`。 */
function fixedText(units: bigint, decimals: number): string {
  const digits = String(units < 0n ? -units : units).padStart(
    decimals + 1,
    "0",
  );
  const integer = decimals ? digits.slice(0, -decimals) : digits;
  const fraction = decimals ? `.${digits.slice(-decimals)}` : "";
  return `${units < 0n ? "-" : ""}${integer}${fraction}`;
}

/**
 * 確認を開いたときに見ていた値の server の起動・Hub・Hub の世代（host の
 * `HubBinding`、terminal connection design §7.1 の 7）。書込みの要求に載せ、
 * host の段階 4 と server の送る直前に、今の値とすべて一致しなければ送らない
 * （`hub_mismatch`）。server へ問い直した値は使わない。
 */
export interface HubBinding {
  instanceId: string;
  hubId: string;
  generation: number;
}

/** 読取りのフレームの `hub` から確認の組を作る。保留（null）・Hub を見分けられない（hubId が無い）ときは組にならない。 */
export function hubBinding(hub: ReadHub | null | undefined): HubBinding | null {
  if (!hub || !hub.instanceId || !hub.hubId) return null;
  return {
    instanceId: hub.instanceId,
    hubId: hub.hubId,
    generation: hub.generation,
  };
}

export function sameHubBinding(
  a: HubBinding | null | undefined,
  b: HubBinding | null | undefined,
): boolean {
  return (
    !!a &&
    !!b &&
    a.instanceId === b.instanceId &&
    a.hubId === b.hubId &&
    a.generation === b.generation
  );
}

/**
 * 確認の小窓を開くときの組。模擬の host（Editor）は Hub へ送らないので組が
 * 要らない（`undefined`）。実の host は今の読取りの `hub` が要り、無ければ
 * `null`（確認を開かない・送らない）。
 */
export function confirmationBinding(host: {
  simulated: boolean;
  hub?: () => ReadHub | null;
}): HubBinding | null | undefined {
  if (host.simulated) return undefined;
  return hubBinding(host.hub?.());
}

/**
 * 開いている確認が、今の読取りの Hub と違うか（instanceId・hubId・世代の
 * どれかが変わった、または保留になった）。違えば小窓を閉じて送らない。
 * 新しい snapshot を反映した後に確認し直す（§3.1）。
 */
export function confirmationStale(
  host: { simulated: boolean; hub?: () => ReadHub | null },
  seen: HubBinding | undefined,
): boolean {
  if (host.simulated) return false;
  return !sameHubBinding(hubBinding(host.hub?.()), seen);
}

/** 確認の間に読取りの Hub が変わって、小窓を閉じたときの文（送っていない）。 */
export const STALE_CONFIRMATION_TEXT =
  "確認の間に Hub が変わりました。送っていません。新しい値で確かめ直してください";

/** 読取りの保留で開いた一括の確認に、後から Hub の値が届いたときの文（自動では結び付けない）。 */
export const HUB_ARRIVED_TEXT =
  "Hub の値が届きました。行を確かめてから実行してください";

/** ボタンか入力か。どちらか 1 つだけを送る。 */
export type OperationChoice = { buttonIndex: number } | { input: string };

/** host の `OperationWriteRequest`（camelCase、未知の項目は拒まれる）。 */
export type OperationWriteRequest = {
  projectId: string;
  projectDigest: string;
  screenId: string;
  objectId: string;
  equipmentId: string;
  slotName: string;
  expectedValue: boolean | number;
  /** 画面直下の表のセルから書くとき（#312 W3b）。Symbol の配置の要素には入れない。 */
  cell?: { row: number; column: number };
  /** 確認を開いたときの組（§7.1 の 7）。host は無い要求を `invalid_request` にする。模擬では無い。 */
  hub?: HubBinding;
} & (
  | { buttonIndex: number; input?: never }
  | { input: string; buttonIndex?: never }
);

export function buildOperationRequest(target: {
  projectId: string;
  projectDigest: string;
  screenId: string;
  objectId: string;
  equipmentId: string;
  slotName: string;
  choice: OperationChoice;
  expectedValue: boolean | number;
  cell?: { row: number; column: number };
  hub?: HubBinding;
}): OperationWriteRequest {
  const base = {
    projectId: target.projectId,
    projectDigest: target.projectDigest,
    screenId: target.screenId,
    objectId: target.objectId,
    equipmentId: target.equipmentId,
    slotName: target.slotName,
    expectedValue: target.expectedValue,
    ...(target.cell
      ? { cell: { row: target.cell.row, column: target.cell.column } }
      : {}),
    ...(target.hub ? { hub: { ...target.hub } } : {}),
  };
  return "buttonIndex" in target.choice
    ? { ...base, buttonIndex: target.choice.buttonIndex }
    : { ...base, input: target.choice.input };
}

/** 確認の小窓（§8）の中身: 機器名・見出し・現在値→書く値・品質。 */
export interface ConfirmationContent {
  equipmentName: string;
  equipmentCode: string;
  label: string;
  /** Good の値の文字（SIM つき）。Good でなければ `--`。 */
  currentText: string;
  /** 品質の語（Good・不良・未接続など）。 */
  quality: string;
  /** ボタンは「見出し（値）」、入力は入力の文字列のまま。 */
  writeText: string;
}

export function confirmationContent(
  equipment: { name: string; code: string },
  row: OperationRow,
  current: SlotPresentation,
  choice: OperationChoice,
): ConfirmationContent {
  let writeText: string;
  if ("buttonIndex" in choice) {
    const button = row.buttons[choice.buttonIndex];
    writeText = button
      ? `${button.label}（${String(button.value)}）`
      : `ボタン ${choice.buttonIndex}`;
  } else writeText = choice.input;
  return {
    equipmentName: equipment.name,
    equipmentCode: equipment.code,
    label: row.label,
    currentText: current.state === "good" ? current.text : "--",
    quality: current.label,
    writeText,
  };
}

/** 記録の区分（host `Outcome`、§5）。 */
export type OperationOutcome =
  "ok" | "refused" | "not_sent" | "stopped" | "failed" | "uncertain";

const outcomeTexts: Record<OperationOutcome, string> = {
  ok: "書込みました",
  refused: "送っていません",
  not_sent: "書込み先へは送られていません",
  stopped: "この端末の書込みは停止中",
  failed: "書込みは成立していません",
  uncertain: "書けたか分かりません。現在値を確かめてください",
};
/** §5 の小窓の表示。知らない区分は結果不明として扱う（fail-closed）。 */
export function outcomeText(outcome: string): string {
  return Object.hasOwn(outcomeTexts, outcome)
    ? outcomeTexts[outcome as OperationOutcome]
    : outcomeTexts.uncertain;
}

/** host が送信中として持っている行（§8）。 */
export const SENDING_TEXT = "送信中";
/** 送信を終えて結果を記録できなかった行（§8）。 */
export const UNRECORDED_TEXT =
  "結果を記録できませんでした。現在値を確かめてください";

/**
 * 理由のコードの日本語（§5）。`refused` は §4 の語（host `reason`）、
 * 送った後は tagclient の `ErrorKind::as_str()`。
 */
const reasonTexts: Record<string, string> = {
  // §4（host `operation_write::reason`）
  invalid_request: "要求の形が正しくありません",
  not_runtime: "運転の画面（Runtime）ではありません",
  auth_unavailable: "認証の状態を読めません",
  phase_unavailable: "運用の段階を確かめられません",
  not_authorized:
    "運転操作の権限がありません（権限を付けた利用者でのログインが要ります）",
  project_changed: "画面の定義が変わりました。小窓を開き直してください",
  unknown_equipment: "機器が見つかりません",
  unknown_slot: "項目が見つかりません",
  no_write_def: "この項目は書込みできません",
  invalid_button: "ボタンが見つかりません",
  invalid_value: "値の書き方が正しくありません",
  out_of_range: "値が範囲の外です",
  unbound: "タグが割り付けられていません",
  catalog_unavailable: "タグの一覧を取得できません",
  catalog_pending: "タグの一覧を更新中です",
  unresolved: "タグが見つかりません",
  tag_disabled: "タグが無効です",
  not_writable: "タグは書込みできません",
  type_mismatch: "タグの型と値が合いません",
  // server が Hub に問えて、Hub が書込みの契約を持たないときだけ（PR-R4）
  hub_unsupported: "Hub が書込みに対応していません",
  no_write_key: "書き用キーが登録されていません",
  busy: "別の書込みを送信中です",
  // 札掛け（equipment-tagout §5、#315）
  tagged_out: "操作禁止の札が掛かっています",
  tag_unknown:
    "札を確かめられないため書けません（scada-server に接続できません）",
  record_failed: "実行記録に書けません",
  // 自動の処理が PLC に結果を返す書込み（S10b A2-4）
  request_withdrawn: "PLC の要求が落ちたので送っていません",
  request_unknown: "PLC の要求が立っているか分からないので送っていません",
  invalid_operator: "利用者名を送れません",
  auth_changed: "利用者または権限が変わりました",
  phase_changed: "運用の段階が変わりました",
  condition_not_met: "書ける条件を満たしていません",
  // 選んで一括（screen-write-entry §6、#312 W4a）
  batch_aborted: "一括を途中で止めたので送っていません",
  batch_cancelled: "一括を取り消したので送っていません",
  // §7（O2c）
  // S9b-5b 以前の行（鍵の接続先の違い）と、server の拒否（server の書く Hub の hub_id がこの端末の確かめた Hub と違う、または無い）
  // 確認を開いたときの値の server の起動・Hub・世代が今と違う（§7.1 の 7）
  hub_mismatch:
    "確認した値の Hub（または server の起動・つなぎ直し）が今と違うので送っていません。確かめ直してください",
  // 読取りの hub が保留（server から Hub の値がまだ届かない）。確認を開かない
  hub_pending: "server から Hub の値が届くまで操作を確認できません",
  // Hub が hub_id を返さない（上流 #1295 より前の Hub）。S9b-5b
  hub_unidentified:
    "Hub を見分けられないため書けません（Hub の更新が必要です）",
  // scada-server を通した書込み（S9b-5b）。端末の host と server の誤りの符号
  server_unavailable: "scada-server に書込みを頼めません",
  hub_unavailable:
    "scada-server が今は書けません（Hub の書き用キーが無いか server に適用した Hub のものではない、または書込み先の Hub を確かめられない）",
  // server の Hub の読取り（PR-R1）
  hub_unreachable: "server から Hub に届きません",
  hub_key_invalid: "Hub が server の読み用キーを受け付けません",
  hub_no_reader: "server に Hub の読み手がありません",
  hub_changed: "確認の間に Hub が変わりました",
  // server の値の購読（PR-R2）
  too_many_tags: "求めるタグが多すぎます（1 端末 4096、server 全体 8192 まで）",
  // server の値の購読で省かれたタグ（PR-R2）と、端末の読取りの中継（PR-R3）
  frame_too_large: "大きすぎて server から送れないタグがあります",
  // TS だけ（S9b-5c）: server の状態の `writer` から、操作の行を押す前に出す。
  server_no_writer:
    "scada-server に Hub の書き用キーが無いため書けません（server の端末の「書込みの端末設定」で登録します）",
  section_timeout: "scada-server の処理が間に合わず送っていません",
  already_relayed: "同じ書込みを scada-server が受け付け済みです",
  unknown_terminal: "scada-server がこの端末を認めていません",
  not_registered: "この端末は scada-server に登録されていません",
  not_embedded: "この端末は scada-server を動かしていません",
  unreachable: "scada-server に接続できません",
  server_stopped: "scada-server が止まっています",
  wrong_service: "接続先が設定の scada-server ではありません",
  certificate_mismatch: "scada-server の証明書が設定と違います",
  setting_corrupt: "scada-server への接続の設定を読めません",
  setting_missing: "scada-server への接続の設定がありません",
  invalid_setting: "scada-server への接続の設定が正しくありません",
  storage_failed: "scada-server の記録に書けません",
  internal: "scada-server の内部の誤りです",
  write_stopped: "この端末の書込みは停止中です",
  key_invalid: "書き用キーが無効です",
  too_soon: "前の書込みから間がありません",
  key_changed: "書き用キーが登録し直されました。もう一度操作してください",
  // TS だけ（Editor の模擬の書込み、O3c-2）。host は返さない。
  simulated_on_hub: "実Hubの購読中は模擬の書込みはできません",
  // 送信のタスクの異常終了（host `operation_db::INTERRUPTED`）
  interrupted: "送信の処理が途中で止まりました",
  // tagclient `ErrorKind::as_str()`（catalog_unavailable・stopped は上と共用）
  invalid_secret: "キーの形式が正しくありません",
  invalid_endpoint: "接続先の設定が正しくありません",
  invalid_tag_selection: "タグの指定が正しくありません",
  duplicate_binding_key: "タグの指定が重複しています",
  duplicate_requested_external_name: "タグの指定が重複しています",
  duplicate_catalog_external_name: "Hub のタグ名が重複しています",
  binding_unresolved: "タグが見つかりません",
  unauthorized: "Hub がキーを認めませんでした",
  transport: "Hub と通信できません",
  protocol_error: "Hub の応答が正しくありません",
  revision_mismatch: "タグの一覧の版が合いません",
  runtime_metadata_mismatch: "Hub の情報が合いません",
  stopped: "Hub との接続が止まっています",
  write_forbidden: "Hub がこのタグへの書込みを許していません",
  write_unavailable: "Hub が書込みを受け付けられない状態です",
  write_rejected: "Hub が書込みを断りました",
  write_failed: "Hub が書込みを成立させられませんでした",
  // Hub の 502 `write_uncertain`（監査 ID つきもある）と、時間切れ・切断の両方。
  write_uncertain: "書込みの結果を確定できませんでした",
  invalid_write_options: "書込みの指定が正しくありません",
  key_revoked: "キーが取り消されています",
  key_expired: "キーの期限が切れています",
  key_tripped: "Hub が書き用キーを止めました",
  key_not_found: "キーが見つかりません",
  credential_rejected: "Hub がキーを認めませんでした",
};
/** The reasons the top bar shows of the Hub and the read: the server's link to
 * its Hub, this terminal's to the server, and the SDK's error kinds. */
const readReasonTextsEn: Record<string, string> = {
  hub_unreachable: "the server cannot reach the Hub",
  hub_key_invalid: "the Hub does not accept the server's read key",
  hub_no_reader: "the server has no connection to a Hub",
  hub_unsupported: "the Hub is not supported",
  hub_unidentified: "the Hub cannot be identified (it needs an update)",
  hub_changed: "the Hub has changed",
  hub_unavailable: "the server cannot use the Hub now",
  hub_pending: "waiting for values from the Hub",
  server_unavailable: "scada-server cannot be used",
  too_many_tags:
    "too many tags (at most 4096 per terminal and 8192 per server)",
  frame_too_large: "some tags are too large for the server to send",
  section_timeout: "scada-server did not answer in time",
  unknown_terminal: "scada-server does not accept this terminal",
  not_registered: "this terminal is not registered with scada-server",
  not_embedded: "this terminal does not run scada-server",
  unreachable: "scada-server cannot be reached",
  server_stopped: "scada-server has stopped",
  wrong_service: "this is not the scada-server in the settings",
  certificate_mismatch: "the certificate of scada-server is different",
  setting_corrupt: "the scada-server settings could not be read",
  setting_missing: "there are no scada-server settings",
  invalid_setting: "the scada-server settings are not valid",
  storage_failed: "scada-server cannot save its records",
  internal: "internal error of scada-server",
  invalid_secret: "the key format is not valid",
  invalid_endpoint: "the connection setting is not valid",
  invalid_tag_selection: "the tag selection is not valid",
  duplicate_binding_key: "a tag is selected twice",
  duplicate_requested_external_name: "a tag is selected twice",
  duplicate_catalog_external_name: "the Hub has two tags with the same name",
  binding_unresolved: "a tag was not found",
  catalog_unavailable: "the tag list could not be read",
  unauthorized: "the Hub did not accept the key",
  transport: "cannot communicate with the Hub",
  protocol_error: "the Hub's answer is not valid",
  revision_mismatch: "the tag list versions do not match",
  runtime_metadata_mismatch: "the Hub information does not match",
  stopped: "the connection to the Hub has stopped",
};
export function reasonText(code: string, locale: DisplayLocale = "ja"): string {
  if (locale === "en")
    return Object.hasOwn(readReasonTextsEn, code)
      ? readReasonTextsEn[code]
      : `reason: ${code}`;
  return Object.hasOwn(reasonTexts, code)
    ? reasonTexts[code]
    : `不明な理由（${code}）`;
}

/**
 * `tag_unknown` の元の理由（host の `tagUnknownCause`、#315 T2b の 3a）。
 * server に届かない・答えが無い（`unreachable`・`timeout` など）は今までの文の
 * まま。それ以外は「接続できません」の代わりに元の理由を出す（表示だけ。符号は
 * `tag_unknown` のまま）。
 */
const tagUnknownCauses: Record<string, string> = {
  not_registered: "この端末は scada-server に未登録",
  unknown_terminal: "この端末の登録が失効",
  tag_unknown:
    "scada-server の札が現場との照合を待っているか、札の記録を読めない",
  server_stopped: "scada-server が止まっている",
  wrong_service: "接続先が登録した scada-server と違う",
  certificate_mismatch: "scada-server の証明書が登録したものと違う",
  invalid_request: "札を確かめる要求を作れない",
};
/** 接続できない・答えが無い（今までの文で足りる）原因。 */
const TAG_UNKNOWN_UNREACHABLE = new Set(["unreachable", "timeout"]);

/** `tag_unknown` の文。原因があれば「（理由: …）」で出す。 */
export function tagUnknownText(cause?: string | null): string {
  if (!cause || TAG_UNKNOWN_UNREACHABLE.has(cause))
    return reasonText("tag_unknown");
  const text = Object.hasOwn(tagUnknownCauses, cause)
    ? tagUnknownCauses[cause]
    : cause;
  return `札を確かめられないため書けません（理由: ${text}）`;
}

/** 札が掛かっている文（掛けた人・時刻・理由、§5 の `tagged_out`）。 */
export function taggedOutText(tag: EquipmentTag): string {
  return `操作禁止の札が掛かっています（${tagSummary(tag)}）`;
}

/**
 * 書込みの答え（host の `WriteResult`）の理由の文。`tagged_out` は host の
 * 検査が添えた札の中身、`tag_unknown` は元の理由を出す（#315 T2b）。中継が
 * 拒んだ `tagged_out` は札を添えないので、コードの文だけになる。
 */
export function writeReasonText(
  result: Pick<WriteResult, "reason" | "taggedOut" | "tagUnknownCause">,
): string | null {
  if (!result.reason) return null;
  if (result.reason === "tagged_out" && result.taggedOut)
    return taggedOutText(result.taggedOut);
  if (result.reason === "tag_unknown")
    return tagUnknownText(result.tagUnknownCause);
  return reasonText(result.reason);
}

/**
 * server が今 Hub へ書けるか（`server_status` の `server.writer`、S9b-5c）。
 * 表示だけに使い、書けるかの正は server の答え（`hub_unavailable`）。server が
 * Editor で動いている間も、適用済みの構成で書くので Runtime と同じ値になる
 * （PR-E1）。
 */
export type ServerWriter = "ready" | "no_writer" | "unknown";

/**
 * server の書き手の有無から、操作の行を押せなくする理由のコード。分からない
 * （古い server・読めない）ときは止めない（送れば server が答える）。
 */
export function serverWriterBlock(
  writer: ServerWriter | null | undefined,
): string | null {
  if (writer === "no_writer") return "server_no_writer";
  return null;
}

/** 記録の最後の 1 件（host の command `operation_view`）。 */
export interface OperationLatest {
  id: string;
  state: "finished" | "sending" | "unrecorded";
  outcome: OperationOutcome | null;
  reason: string | null;
  requestedAtMs: number;
  finishedAtMs: number | null;
  tag: string | null;
  value: unknown;
  /** Hub の監査行の id（Rust の `Option<i64>`）。成功で得られたときだけ。 */
  auditId: number | null;
}
export interface OperationView {
  /** 適用中の Project。無いときは null（`blocked` は `project_changed`）。 */
  projectId: string | null;
  projectDigest: string | null;
  /** 操作の行を押せなくする理由のコード。null は押せる。 */
  blocked: string | null;
  /** `blocked` が `tag_unknown` のときの元の理由（#315 T2b の 3a、表示だけ）。 */
  tagUnknownCause?: string | null;
  phase: string;
  slots: {
    slot: string;
    latest: OperationLatest | null;
    /**
     * 行だけを押せなくする理由のコード（`condition_not_met`、札の
     * `tagged_out`）。null は押せる。
     */
    blocked?: string | null;
    /** `blocked` が `tagged_out` のときの札（確認の小窓の前の検査、#315 T2b）。 */
    taggedOut?: EquipmentTag | null;
  }[];
}

/** host の `WriteResult`（command `operation_write` の答え、§5）。 */
export interface WriteResult {
  outcome: OperationOutcome;
  reason: string | null;
  tag: string | null;
  value: unknown;
  auditId: number | null;
  recordId: string | null;
  /** 送信を終えたが結果を記録できなかった。 */
  unrecorded: boolean;
  /**
   * host の「3 の後」の検査で `tagged_out` にした札（掛けた人・時刻・理由、
   * #315 T2a）。中継が拒んだときは無い。
   */
  taggedOut?: EquipmentTag;
  /** `tag_unknown` の元の理由（#315 T2b の 3a、表示だけ）。 */
  tagUnknownCause?: string;
}
