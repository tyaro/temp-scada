// 切替スイッチ（#312 W2a）の描画の判定。仕様: docs/design/runtime/screen-write-entry.md §4.2
import type { EquipmentSlot } from "./equipment";
import { selectedButtonIndex } from "./operation";
import type { SwitchShape } from "./project";
import type { SlotPresentation } from "./slot-presentation";

export interface SwitchCell {
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
  /** 今の値に当たるボタン（Good の値が一致するもの）。 */
  lit: boolean;
}

/**
 * 描くもの。`placeholder` は機器・`write.buttons` が無いとき（Symbol 定義の
 * 編集中・種別の slot に操作のボタンが無い）の仮の表示で、見出しだけを出す。
 * `buttons` は図形の矩形を `direction` に等分したボタン。`unavailable` は値が
 * Good でない（どれも点けず、破線と「!」）。
 */
export type SwitchPlan =
  | { kind: "placeholder"; heading: string }
  | {
      kind: "buttons";
      heading: string;
      cells: SwitchCell[];
      unavailable: boolean;
    };

/**
 * 配置の機器の種別の同じ名前の slot（`symbolEquipmentSlot` で型が合うもの）と
 * その読取から、並べるボタンと点けるボタンを決める。点ける規則は小窓の
 * モードの強調（`selectedButtonIndex`）と同じ。
 */
export function switchPlan(
  shape: Pick<SwitchShape, "slotBinding" | "direction">,
  width: number,
  height: number,
  slot: EquipmentSlot | undefined,
  display: SlotPresentation | undefined,
): SwitchPlan {
  const buttons = slot?.write?.buttons ?? [];
  const heading =
    slot?.write?.label ?? slot?.label ?? shape.slotBinding.slotName;
  if (!slot || buttons.length === 0) return { kind: "placeholder", heading };
  const selected =
    display === undefined
      ? null
      : selectedButtonIndex(
          {
            slotName: slot.name,
            slotType: slot.type,
            label: heading,
            buttons: buttons.map((button, index) => ({ index, ...button })),
            input: null,
            when: null,
          },
          display,
        );
  const count = buttons.length;
  const row = shape.direction === "row";
  const cells = buttons.map((button, index) => ({
    label: button.label,
    x: row ? (width * index) / count : 0,
    y: row ? 0 : (height * index) / count,
    width: row ? width / count : width,
    height: row ? height : height / count,
    lit: selected === index,
  }));
  return {
    kind: "buttons",
    heading,
    cells,
    unavailable: display?.state !== "good",
  };
}
