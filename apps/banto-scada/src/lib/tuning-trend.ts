import type { TrendData, TrendPen } from "@banto-industrial/trend";
import type { LiveTrendView } from "./history/live-trend-controller";
import type { HistoryContext } from "./history/workspace-model";
import type { TrendDefinition } from "./trend-definitions";
import type { EquipmentSlot, SlotScale } from "./equipment";
import { equipmentReadDetails } from "./equipment-read-details";
import { slotHeading } from "./faceplate-bars";
import type { EquipmentContext } from "./symbol-slots";

/**
 * チューニングの窓のトレンド（instrument-faceplate §5、#311 F6a）。
 * ペンは `scale` を持つ採用した number slot。記録していない値は「開始」から
 * 窓の間だけ端末で貯める（この窓で収集）。記録している slot（記録の対応に外部名が
 * ある slot）は、常時表示と同じ口で開いたときから過去を描いて右へ伸ばす（F6b）。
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
  /** 割り付けたタグの外部名。記録の系列を引く鍵（未割付は null）。 */
  externalName: string | null;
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
  const adopted = new Map(
    details.rows.map((row) => [row.name, row.externalName]),
  );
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
      externalName: adopted.get(slot.name) ?? null,
    }));
}

/** 過去を描く幅（1 時間、§5 の既定）。 */
export const TUNING_HISTORY_MS = 60 * 60 * 1000;
/** 保存トレンド定義の上限と同じ、1 つの定義に載せるペンの数。 */
const MAX_DEFINITION_PENS = 8;

/**
 * 記録しているペン（slot の名前 → 系列 ID）。context の系列の `label` は外部名
 * なので、外部名が 1 つの系列にだけ当たる slot を記録のペンにする（§5 の案 A）。
 * 保存トレンド定義と同じく系列は 8 本まで（超えた分は「この窓で収集」）。同じタグを
 * 割り付けた slot は同じ系列を指す（定義では 1 本にまとめる）。
 */
export function tuningRecordedPens(
  pens: readonly TuningTrendPen[],
  context: HistoryContext | undefined,
): Map<string, string> {
  const recorded = new Map<string, string>();
  if (!context) return recorded;
  for (const pen of pens) {
    if (pen.externalName === null) continue;
    const series = context.series.filter(
      (row) => row.label === pen.externalName,
    );
    if (series.length !== 1) continue;
    const seriesId = series[0].seriesId;
    const known = new Set(recorded.values());
    if (!known.has(seriesId) && known.size >= MAX_DEFINITION_PENS) continue;
    recorded.set(pen.name, seriesId);
  }
  return recorded;
}

/**
 * 記録のペンをその場の定義にする（Project には入れない）。ID は機器ごと。
 * 色は保存の形のために置くだけで、描くときはテーマの枠（`colorSlot`）を使う。
 */
export function tuningTrendDefinition(
  equipmentId: string,
  pens: readonly TuningTrendPen[],
  recorded: ReadonlyMap<string, string>,
  context: HistoryContext,
): TrendDefinition | undefined {
  // 保存の形は同じ系列のペンを 2 本持てないので、系列ごとに最初の slot で 1 本。
  const seen = new Set<string>();
  const list = pens.filter((pen) => {
    const seriesId = recorded.get(pen.name);
    if (seriesId === undefined || seen.has(seriesId)) return false;
    seen.add(seriesId);
    return true;
  });
  if (!list.length) return undefined;
  return {
    id: `tuning.${equipmentId}`.slice(0, 64),
    name: "チューニングの窓",
    historianNamespace: context.historianNamespace,
    pens: list.map((pen, index) => ({
      id: `pen.${index + 1}`,
      seriesId: recorded.get(pen.name)!,
      label: pen.label,
      color: "#000000",
    })),
    windowMs: TUNING_HISTORY_MS,
    mode: "minmax",
    maxPointsPerSeries: Math.min(2000, Math.floor(8000 / list.length)),
  };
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

  /** ペンの貯めた点（読み取り専用の写し）。 */
  samples(name: string): readonly { tMs: number; value: number | null }[] {
    return [...(this.#samples.get(name) ?? [])];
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

const chartPen = (
  pen: TuningTrendPen,
  id: string,
  label: string,
  right: boolean,
): TrendPen => ({
  id,
  label,
  colorSlot: pen.colorSlot,
  ...(pen.unit !== undefined ? { unit: pen.unit } : {}),
  ...(pen.decimals !== undefined ? { decimals: pen.decimals } : {}),
  yMin: pen.min,
  yMax: pen.max,
  ...(right ? { axis: "right" as const } : {}),
});

/** 図の左右の目盛の持ち主（slot の表示名）と、目盛の無いペンがあるか。 */
export type TuningAxisOwners = {
  left: string | null;
  right: string | null;
  unscaled: boolean;
};

/**
 * 部品へ渡すペンとデータ。記録のペンは常時表示の出力（segment ごとのペン）を、
 * それ以外は窓で貯めた点を使う。縦軸は、図に実際に渡す slot の 1 本目が左、
 * 2 本目が右で、各ペンの `scale` を既定にする（記録が未到着で描かない slot は
 * 数えない）。範囲は両方を合わせた範囲（取っていない時刻は描かない）。
 */
export function tuningChartModel(
  pens: readonly TuningTrendPen[],
  recorded: ReadonlyMap<string, string>,
  collected: TrendData | null,
  live: LiveTrendView | undefined,
): { pens: TrendPen[]; data: TrendData | null; owners: TuningAxisOwners } {
  // slot ごとに図へ渡す部品を先に決める（記録のペンは届いた segment だけ）。
  const drawn = pens
    .map((pen) => {
      const seriesId = recorded.get(pen.name);
      return {
        pen,
        parts:
          seriesId === undefined
            ? null
            : (live?.pens ?? []).filter((item) => item.seriesId === seriesId),
      };
    })
    .filter((slot) => slot.parts === null || slot.parts.length > 0);
  const chart: TrendPen[] = [];
  /** 同じ系列を 2 つめ以降の slot で描くときの別名（部品のペンの id は一意）。 */
  const aliases: Record<string, TrendData["series"][string]> = {};
  const used = new Set<string>();
  drawn.forEach(({ pen, parts }, index) => {
    const right = index === 1;
    // 3 本以上のとき、左右の目盛の持ち主と目盛の無いペンを名前に出す（右は
    // 部品が「（右軸）」を足す）。目盛の無いペンは各自の範囲で描かれる。
    const axisNote =
      drawn.length < 3
        ? ""
        : index === 0
          ? "・左の目盛"
          : right
            ? ""
            : "・目盛なし";
    if (parts === null) {
      chart.push(
        chartPen(
          pen,
          pen.name,
          `${pen.label}（この窓で収集${axisNote}）`,
          right,
        ),
      );
      return;
    }
    parts.forEach((part, at) => {
      let id = part.id;
      if (used.has(id)) {
        id = JSON.stringify([part.id, pen.name]);
        aliases[id] = live?.data?.series[part.id];
      }
      used.add(id);
      chart.push(
        chartPen(
          pen,
          id,
          parts.length > 1
            ? `${pen.label}（記録 ${at + 1}/${parts.length}${axisNote}）`
            : `${pen.label}（記録${axisNote}）`,
          right,
        ),
      );
    });
  });
  const owners: TuningAxisOwners = {
    left: drawn[0]?.pen.label ?? null,
    right: drawn[1]?.pen.label ?? null,
    unscaled: drawn.length >= 3,
  };
  const ranges = [collected?.range, live?.data?.range].filter(
    (range) => range !== undefined,
  );
  const data: TrendData | null = ranges.length
    ? {
        range: {
          startMs: Math.min(...ranges.map((range) => range.startMs)),
          endMs: Math.max(...ranges.map((range) => range.endMs)),
        },
        series: {
          ...(collected?.series ?? {}),
          ...(live?.data?.series ?? {}),
          ...aliases,
        },
      }
    : null;
  return { pens: chart, data, owners };
}

/** 縦軸スケールの手で入れた最小・最大（§5。窓の間だけで保存しない）。 */
export type TuningAxisRange = { min: number; max: number };

/**
 * 縦軸スケールの入力を読む。両方とも有限の数で、最小が最大より小さいときだけ
 * 範囲を返し、それ以外は誤りの文を返す。
 */
export function tuningAxisRange(
  minText: string,
  maxText: string,
): TuningAxisRange | string {
  const read = (text: string) =>
    text.trim() === "" ? Number.NaN : Number(text.trim());
  const min = read(minText);
  const max = read(maxText);
  if (!Number.isFinite(min) || !Number.isFinite(max))
    return "最小と最大に数を入れてください";
  if (min >= max) return "最小は最大より小さくしてください";
  return { min, max };
}

/** 手で変えた縦軸をペンに当てる（無いペンは `scale` のまま）。 */
export function withTuningAxes(
  pens: readonly TuningTrendPen[],
  axes: ReadonlyMap<string, TuningAxisRange>,
): TuningTrendPen[] {
  return pens.map((pen) => {
    const axis = axes.get(pen.name);
    return axis ? { ...pen, min: axis.min, max: axis.max } : pen;
  });
}
