import type { TrendData, TrendPen } from "@banto-industrial/trend";
import type { EquipmentSlot, SlotScale } from "./equipment";
import { equipmentReadDetails } from "./equipment-read-details";
import { slotHeading } from "./faceplate-bars";
import type { EquipmentContext } from "./symbol-slots";

/**
 * チューニングの窓のトレンド（instrument-faceplate §5、#311 F6a）。
 * ペンは `scale` を持つ採用した number slot。記録していない値は「開始」から
 * 窓の間だけ端末で貯める（この窓で収集）。記録のペン（履歴から過去を描く）は F6b。
 */

/** 収集の周期（ミリ秒）。1 秒ごとに今の読取の値を 1 点取る。 */
export const TUNING_SAMPLE_MS = 1000;
/** 1 ペンに貯める点の上限（1 時間ぶん）。超えたら古い方から捨てる。 */
export const TUNING_SAMPLE_LIMIT = 3600;

export type TuningTrendPen = {
  /** slot の名前（ペンの id）。 */
  name: string;
  label: string;
  unit?: string;
  decimals?: number;
  min: number;
  max: number;
  /** 宣言の順のテーマのグラフの色の枠（1 から）。 */
  colorSlot: number;
};

type ScaledSlot = EquipmentSlot & { scale: SlotScale };

const scaled = (slot: EquipmentSlot): slot is ScaledSlot =>
  slot.type === "number" && !!slot.scale;

/** 機器のトレンドのペン。採用した `scale` を持つ number slot を宣言の順で。 */
export function tuningTrendPens(
  equipmentId: string,
  context: EquipmentContext,
): TuningTrendPen[] {
  const details = equipmentReadDetails(equipmentId, context);
  if (!details) return [];
  const adopted = new Set(details.rows.map((row) => row.name));
  return details.type.slots
    .filter(scaled)
    .filter((slot) => adopted.has(slot.name))
    .map((slot, index) => ({
      name: slot.name,
      label: slotHeading(slot),
      ...(slot.scale.unit !== undefined ? { unit: slot.scale.unit } : {}),
      ...(slot.scale.decimals !== undefined
        ? { decimals: slot.scale.decimals }
        : {}),
      min: slot.scale.min,
      max: slot.scale.max,
      colorSlot: (index % 16) + 1,
    }));
}

/** ペンの今の値。Good の number だけ値を持ち、それ以外は null（線を切る）。 */
export function tuningTrendValues(
  equipmentId: string,
  context: EquipmentContext,
  pens: readonly Pick<TuningTrendPen, "name">[],
): Map<string, number | null> {
  const details = equipmentReadDetails(equipmentId, context);
  const values = new Map<string, number | null>();
  for (const pen of pens) {
    const display = details?.rows.find((row) => row.name === pen.name)?.display;
    values.set(
      pen.name,
      display?.state === "good" && display.value.type === "number"
        ? display.value.value
        : null,
    );
  }
  return values;
}

export type TuningCollectState = "idle" | "collecting" | "stopped";

type Sample = { tMs: number; value: number | null };

/**
 * この窓で収集するペンの値を貯める。窓ごとに 1 つ持ち、窓を閉じたら捨てる。
 * 時刻は窓が値を取った時刻（1 秒ごと）。読取の値の時刻は値が変わったときにしか
 * 進まないので、それを使うと変わらない間に線が切れる。
 */
export class TuningCollector {
  #state: TuningCollectState = "idle";
  #startedMs: number | undefined;
  #samples = new Map<string, Sample[]>();
  /** 最後に足した点の周期判定の時刻（単調な時計）。 */
  #lastTickMs: number | undefined;

  get state() {
    return this.#state;
  }
  /** 最後に「開始」した時刻。クリアで消える。 */
  get startedMs() {
    return this.#startedMs;
  }
  /** 貯めている点の数（ペンのうち最も多いもの）。 */
  get count() {
    let count = 0;
    for (const list of this.#samples.values())
      count = Math.max(count, list.length);
    return count;
  }

  start(nowMs: number) {
    if (this.#state === "collecting") return;
    this.#state = "collecting";
    this.#startedMs = nowMs;
  }
  stop() {
    if (this.#state === "collecting") this.#state = "stopped";
  }
  /** 貯めた点を消す。収集中なら続ける。 */
  clear() {
    this.#samples.clear();
    this.#lastTickMs = undefined;
    if (this.#state === "stopped") {
      this.#state = "idle";
      this.#startedMs = undefined;
    }
  }

  /**
   * 収集中なら 1 点ずつ足す。足したら true。
   *
   * 周期の判定は単調な時計 `tickMs`（既定は `nowMs`。画面は `performance.now()`）で、
   * 前の点から周期の半分に満たない呼び出しだけ捨てる（「開始」の直後のタイマーなど
   * の重なり）。タイマーが数 ms 早く来ても一周期まるごとは捨てない。横軸の時刻は
   * 壁時計 `nowMs`。壁時計が戻ったら、戻った時刻より後の点を捨てて続ける（止まらない）。
   * 長く止まった間は埋めない（点の間が空けば部品が線を切る）。
   */
  sample(
    nowMs: number,
    values: ReadonlyMap<string, number | null>,
    tickMs: number = nowMs,
  ) {
    if (
      this.#state !== "collecting" ||
      !Number.isFinite(nowMs) ||
      !Number.isFinite(tickMs)
    )
      return false;
    if (
      this.#lastTickMs !== undefined &&
      tickMs >= this.#lastTickMs &&
      tickMs - this.#lastTickMs < TUNING_SAMPLE_MS / 2
    )
      return false;
    this.#lastTickMs = tickMs;
    for (const [name, value] of values) {
      const list = this.#samples.get(name) ?? [];
      // 壁時計が戻った: 横軸は昇順でなければならないので、先の点を捨てる。
      while (list.length && list[list.length - 1].tMs >= nowMs) list.pop();
      list.push({
        tMs: nowMs,
        value: value !== null && Number.isFinite(value) ? value : null,
      });
      if (list.length > TUNING_SAMPLE_LIMIT)
        list.splice(0, list.length - TUNING_SAMPLE_LIMIT);
      this.#samples.set(name, list);
    }
    return true;
  }

  /** 描く範囲と系列。点が無ければ null。 */
  data(): TrendData | null {
    let startMs = Infinity;
    let endMs = -Infinity;
    for (const list of this.#samples.values()) {
      if (!list.length) continue;
      startMs = Math.min(startMs, list[0].tMs);
      endMs = Math.max(endMs, list[list.length - 1].tMs);
    }
    if (!Number.isFinite(startMs)) return null;
    return {
      range: { startMs, endMs: endMs + TUNING_SAMPLE_MS },
      series: Object.fromEntries(
        [...this.#samples].map(([name, list]) => [
          name,
          {
            kind: "samples" as const,
            binMs: TUNING_SAMPLE_MS,
            bins: list.map(({ tMs, value }) => ({
              tMs,
              min: value,
              max: value,
            })),
          },
        ]),
      ),
    };
  }
}

/** 部品へ渡すペン。縦軸は 1 本目が左、2 本目が右で、各ペンの `scale` を既定にする。 */
export function tuningChartPens(pens: readonly TuningTrendPen[]): TrendPen[] {
  return pens.map((pen, index) => ({
    id: pen.name,
    label: `${pen.label}（この窓で収集）`,
    colorSlot: pen.colorSlot,
    ...(pen.unit !== undefined ? { unit: pen.unit } : {}),
    ...(pen.decimals !== undefined ? { decimals: pen.decimals } : {}),
    yMin: pen.min,
    yMax: pen.max,
    ...(index === 1 ? { axis: "right" as const } : {}),
  }));
}
