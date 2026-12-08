/**
 * 画面の上から設定値を書く（#312 W1b、docs/design/runtime/screen-write-entry.md
 * §4.1・§5）。Symbol 定義の中の `press: "write"` の Text・表のセルを、配置の
 * 機器で押せるかの判定と、入力の小窓の Enter の 2 段の遷移。入力の検査・
 * 要求の組み立て・結果の文は operation.ts・operation-faceplate.ts の関数を使う。
 */
import type { EquipmentSlot } from "./equipment";
import type { SymbolDefinition, TableShape } from "./project";
import {
  resolveTableEquipmentSlot,
  symbolEquipmentSlot,
  type EquipmentContext,
} from "./symbol-slots";
import { tableCellBoxes } from "./table";
import { switchPlan } from "./switch-shape";
import type {
  ConfirmationContent,
  HubBinding,
  OperationChoice,
} from "./operation";
import type { OperationPlacement } from "./operation-faceplate";
import type { SlotPresentation } from "./slot-presentation";

/**
 * 押したときに開くもの。`input` は数値の入力、`buttons` は bool・state のボタンの選択、
 * `switch` は切替スイッチのボタン（選択を挟まずに確認、§5.2）。
 */
export type PressWriteKind = "input" | "buttons" | "switch";

/**
 * 配置の機器の slot が、その場で書ける形か（§4.1 最後の項目）。数値は
 * `write.input`、bool・state は `write.buttons` を持つときだけ。持たなければ
 * null（`press: "write"` が無いのと同じに、押すと機器の小窓）。
 */
export function pressWriteKind(
  slot: EquipmentSlot | undefined,
): Exclude<PressWriteKind, "switch"> | null {
  if (!slot?.write) return null;
  if (slot.type === "number") return slot.write.input ? "input" : null;
  return slot.write.buttons?.length ? "buttons" : null;
}

/** 配置の中の押せる要素 1 つ。`box` は子の要素のローカル座標。 */
export interface PressWriteTarget {
  /** 子の要素の id（表のセルは `id:行:列`）。結果の印の鍵に使う。 */
  key: string;
  childId: string;
  slotName: string;
  /** 見出し（`write.label`、無ければ slot の `label`、slot 名）。 */
  label: string;
  kind: PressWriteKind;
  cell?: { row: number; column: number };
  /** 切替スイッチのボタンの番号（`write.buttons` の並び）と見出し。 */
  button?: { index: number; label: string };
  /**
   * 結果の印の鍵（切替スイッチはボタンで共通の子の id）。無ければ `key`。
   * 切替スイッチの印は最初のボタンの左上に 1 つだけ描く（右上は W2a の
   * 品質の「!」）。
   */
  markKey?: string;
  /**
   * 画面直下の表のセル（W3b）の機器。機器の文脈は配置ではなくセルの
   * `equipmentSlot` から取る（`childId` は空、`box` は表の配置のローカル座標）。
   */
  equipment?: { id: string; code: string };
  box: { x: number; y: number; width: number; height: number };
}

/**
 * Symbol の配置で押すとその場で書ける要素（表示される Text と表のセル、
 * 切替スイッチのボタン）。機器の種別の同じ名前の slot が書ける形でなければ
 * 入れない。切替スイッチは `switchPlan` の矩形でボタンごとに 1 つ
 * （`write.buttons` が無い仮の表示は入れず、押すと機器の小窓）。
 */
export function pressWriteTargets(
  definition: SymbolDefinition,
  equipmentId: string,
  context: EquipmentContext | undefined,
): PressWriteTarget[] {
  const writable = (slotName: string) => {
    const slot = symbolEquipmentSlot(
      definition,
      slotName,
      equipmentId,
      context,
    );
    const kind = pressWriteKind(slot);
    return kind && slot
      ? { slotName, kind, label: slot.write?.label || slot.label || slotName }
      : null;
  };
  return definition.objects
    .filter((child) => child.visible !== false && "width" in child)
    .sort((a, b) => a.order - b.order)
    .flatMap((child): PressWriteTarget[] => {
      if (!("width" in child)) return [];
      const shape = child.shape;
      if (shape.type === "switch") {
        const slotName = shape.slotBinding.slotName;
        const slot = symbolEquipmentSlot(
          definition,
          slotName,
          equipmentId,
          context,
        );
        const plan = switchPlan(
          shape,
          child.width,
          child.height,
          slot,
          undefined,
        );
        if (plan.kind !== "buttons") return [];
        return plan.cells.map((cell, index) => ({
          key: `${child.id}#${index}`,
          childId: child.id,
          slotName,
          label: plan.heading,
          kind: "switch" as const,
          button: { index, label: cell.label },
          markKey: child.id,
          box: { x: cell.x, y: cell.y, width: cell.width, height: cell.height },
        }));
      }
      if (shape.type === "text") {
        const slotName = shape.slotBinding?.slotName;
        const found =
          shape.press === "write" && slotName ? writable(slotName) : null;
        return found
          ? [
              {
                key: child.id,
                childId: child.id,
                ...found,
                box: { x: 0, y: 0, width: child.width, height: child.height },
              },
            ]
          : [];
      }
      if (shape.type !== "table") return [];
      return tableCellBoxes(shape, child.width, child.height).flatMap((box) => {
        const slotName = box.cell.slotBinding?.slotName;
        const found =
          box.cell.press === "write" && slotName ? writable(slotName) : null;
        return found
          ? [
              {
                key: `${child.id}:${box.row}:${box.column}`,
                childId: child.id,
                ...found,
                cell: { row: box.row, column: box.column },
                box: {
                  x: box.x,
                  y: box.y,
                  width: box.width,
                  height: box.height,
                },
              },
            ]
          : [];
      });
    });
}

/**
 * 画面直下の表で押すとその場で書けるセル（#312 W3b、§4.3）。`equipmentSlot` と
 * `press: "write"` を持ち、機器の種別の同じ slot が書ける形のセルだけ。持たない
 * セルは `press` が無いのと同じ（枠を出さず、押しても何もしない）。
 */
export function screenTablePressTargets(
  shape: TableShape,
  width: number,
  height: number,
  context: EquipmentContext | undefined,
): PressWriteTarget[] {
  return tableCellBoxes(shape, width, height).flatMap((box) => {
    const ref = box.cell.equipmentSlot;
    if (!ref || box.cell.press !== "write") return [];
    const { slot, code } = resolveTableEquipmentSlot(
      ref.equipmentId,
      ref.slotName,
      context,
    );
    const kind = pressWriteKind(slot);
    if (!kind || !slot || code === undefined) return [];
    return [
      {
        key: `cell:${box.row}:${box.column}`,
        childId: "",
        slotName: ref.slotName,
        label: slot.write?.label || slot.label || ref.slotName,
        kind,
        cell: { row: box.row, column: box.column },
        equipment: { id: ref.equipmentId, code },
        box: { x: box.x, y: box.y, width: box.width, height: box.height },
      },
    ];
  });
}

/** 画面の要素を押して書く要求。`mark` は要素の横の結果の印の鍵。 */
export interface PressWriteRequest {
  equipmentId: string;
  slotName: string;
  placement: OperationPlacement;
  mark: string;
  /**
   * 切替スイッチで押したボタンの番号（§5.2）。小窓は選択を挟まずにこの
   * ボタンの確認を出す。要求（`operation_write`）には押した子の要素を入れない。
   */
  buttonIndex?: number;
  /**
   * 押したときの印の世代（画面・Project・モードを替えるたびに進む）。結果が
   * 返ったときに世代が違えば印に反映しない（遅い応答で古い印を出さない）。
   */
  epoch?: number;
}

/** 結果の印の鍵（押した画面・配置・要素）。 */
export function pressMarkKey(
  placement: OperationPlacement,
  targetKey: string,
): string {
  return `${placement.screenId}\u0000${placement.objectId}\u0000${targetKey}`;
}

/**
 * 機器の入力の小窓が開いているところへ、要素を押し直したときの扱い
 * （#470 レビュー）。切替スイッチ（`buttonIndex`）は、同じ印の要求が送信中
 * （`sending` が今の要求）なら小窓を作り直さず前面に出すだけ（端末で送信は
 * 1 つ、段階3 §8）。それ以外は押した要求に替える（Text の W1b は従来どおり）。
 */
export function pressWriteReopen(
  current: PressWriteRequest | undefined,
  sending: PressWriteRequest | undefined,
  next: PressWriteRequest,
): "replace" | "front" {
  if (next.buttonIndex === undefined || !current || sending !== current)
    return "replace";
  return current.mark === next.mark && current.epoch === next.epoch
    ? "front"
    : "replace";
}

/**
 * 印ごとの結果の世代（最後に実行した要求）の次の値（#470 レビュー）。
 * 実行で送信を始めたとき（`busy` が true）だけ、その要求に進める。押しただけ・
 * 取消・Esc・送信の終わりでは変えない（未送信の要求で先の結果を捨てない）。
 */
export function pressLatestOnSending(
  latest: PressWriteRequest | undefined,
  request: PressWriteRequest,
  busy: boolean,
): PressWriteRequest | undefined {
  return busy ? request : latest;
}

/**
 * 送った結果を印に反映するか（#470 レビュー）。切替スイッチのボタンは印の鍵を
 * 共有するので、その印へ最後に実行した要求（`latest`、`pressLatestOnSending`）の
 * 結果だけを採る（閉じた小窓・古い押下の遅い応答で後の結果を消さない）。Text は
 * 従来どおり採る。
 */
export function pressResultCurrent(
  latest: PressWriteRequest | undefined,
  request: PressWriteRequest,
): boolean {
  return request.buttonIndex === undefined || latest === request;
}

/**
 * 入力の小窓の段（§5.1）。`confirm` は小窓の下段に「現在値 → 書く値」を
 * 出している段で、`shownAt` はその表示を出した時刻（`performance.now()` と
 * 同じ時計。キーの `event.timeStamp` と比べる）。
 */
export type PressStage =
  | { stage: "input" }
  | {
      stage: "confirm";
      choice: OperationChoice;
      expectedValue: boolean | number;
      content: ConfirmationContent;
      shownAt: number;
      /** 確認を開いたときの読取りの Hub（§7.1 の 7）。模擬では無い。 */
      hub?: HubBinding;
    }
  | { stage: "sending" }
  | { stage: "done" };

/**
 * Enter の押し下げ（keydown）で何をするか。押しっぱなしの繰り返し
 * （`repeat`）は何もしない。入力の段では確認へ進め、確認の段では確認の
 * 表示の後に押し下げた Enter だけで送る（確認の表示の前から押していた
 * Enter・確認へ進めた Enter では送らない）。
 */
export function pressEnterAction(
  stage: PressStage,
  key: { repeat: boolean; timeStamp: number },
): "confirm" | "send" | "ignore" {
  if (key.repeat) return "ignore";
  if (stage.stage === "input" || stage.stage === "done") return "confirm";
  if (stage.stage === "confirm" && key.timeStamp > stage.shownAt) return "send";
  return "ignore";
}

/**
 * 入力欄の初めの文字（現在値で埋める）。Good の数値だけを、入力の小数桁
 * （`decimals`、無ければそのままの表記）で出す。それ以外は空。
 */
export function pressInputText(
  display: SlotPresentation,
  decimals: number | null,
): string {
  if (display.state !== "good" || display.value.type !== "number") return "";
  const value = display.value.value;
  if (!Number.isFinite(value)) return "";
  return decimals === null ? String(value) : value.toFixed(decimals);
}
