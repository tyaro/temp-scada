/**
 * サンプルを開いたときの Editor の模擬の初期値（#311 F2a）。サンプルの
 * Project JSON とは分けて持ち、保存データにも Runtime にも入らない。
 * App はサンプルの採用のときだけこれを模擬値にし、ほかの採用では空にする。
 * 実 Hub を購読しているあいだは、模擬値は表示に重ねない（既存の規則）。
 */
import {
  emptySimulation,
  seededSimulation,
  type Simulation,
} from "./operation-simulation";
import type { Project } from "./project";
import type { SlotValue } from "./slot-presentation";

const number = (value: number): SlotValue => ({ type: "number", value });

/** 計器のサンプル（`examples/instrument-faceplate.project.json`）の projectId。 */
export const INSTRUMENT_SAMPLE_PROJECT_ID =
  "0199f900-0000-7000-8000-000000000001";

/**
 * 計器のサンプルの初期値（タグごと）。PV・棒・モード（TIC-01 は自動、
 * TIC-02 は手動）が最初から見えるようにする。
 */
export const INSTRUMENT_SAMPLE_VALUES: Readonly<Record<string, SlotValue>> = {
  "Sample.Loop1.PV": number(72.4),
  "Sample.Loop1.SV": number(75),
  "Sample.Loop1.MV": number(38.5),
  "Sample.Loop1.MODE": number(2),
  "Sample.Loop2.PV": number(118.6),
  "Sample.Loop2.SV": number(120),
  "Sample.Loop2.MV": number(54.2),
  "Sample.Loop2.MODE": number(1),
  "Sample.Ind1.PV": number(63.8),
  "Sample.Ind2.PV": number(41.2),
  "Sample.Out1.PV": number(47.5),
};

const SAMPLE_VALUES: ReadonlyMap<
  string,
  Readonly<Record<string, SlotValue>>
> = new Map([[INSTRUMENT_SAMPLE_PROJECT_ID, INSTRUMENT_SAMPLE_VALUES]]);

/**
 * Project を採用したときの模擬値。初期値を持つサンプルを開いたときだけ
 * それを入れ、ほか（ファイル・新規・初期値の無いサンプル）は空にする。
 */
export function simulationForAdoption(
  project: Project,
  source: "sample" | "file" | "new",
  nowMs: number,
): Simulation {
  const projectId = project.manifest.projectId;
  const values = source === "sample" ? SAMPLE_VALUES.get(projectId) : undefined;
  return values
    ? seededSimulation(projectId, values, nowMs)
    : emptySimulation();
}
