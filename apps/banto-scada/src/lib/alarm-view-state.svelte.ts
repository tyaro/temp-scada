import type { AlarmSnapshot } from "./alarm-mirror";
import type { AlarmDefinition, AlarmSettings } from "./alarms";
import { alarmLabelView, type AlarmLabelView } from "./alarm-tables";
import type { DisplayLocale } from "./localization.svelte";
import type { AlarmOverride } from "./provisional-gate";
import { alarmConditionView, type AlarmView } from "./alarm-view";
import {
  alarmBannerView,
  alarmHeldText,
  type AlarmBannerView,
} from "./alarm-banner";
import { alarmListCurrent, type AlarmListCurrent } from "./alarm-list";
import { alarmValueColor, type AlarmValueColor } from "./alarm-value-color";

/**
 * 画面全体で使う警報の現在の状態（時計の clock-ticker と同じくモジュールの $state で配る）。
 * App が snapshot と編集中の Project を書き、小札は編集・プレビュー・運転表示のどこで
 * 描いても同じ状態を読む。仕様: docs/design/graphics/alarm-badge.md
 */
// 書く関数は読まない（App の $effect が書くので、読み書きが同じ effect に入らないようにする）。
let snapshot = $state.raw<AlarmSnapshot | null>(null);
/** snapshot の取得の失敗。直前の snapshot は残るので、一覧はこれを先に見る。 */
let readError = $state.raw<string | null>(null);
let projectId = $state.raw<string | null>(null);
let projectRevision = $state.raw(0);
let originalLocale = $state.raw<DisplayLocale>("ja");
let blinkUnacked = $state.raw(false);
let definitions = $state.raw<readonly AlarmDefinition[]>([]);
let settings = $state.raw<AlarmSettings | undefined>();
/** Engine の状態の代わりに帯へ出すもの（切替の保留など、#480 P6b-5b）。 */
let override = $state.raw<AlarmOverride | null>(null);

export function setAlarmViewOverride(next: AlarmOverride | null): void {
  override = next;
}

export function setAlarmViewSnapshot(next: AlarmSnapshot | null): void {
  snapshot = next;
}

export function setAlarmViewReadError(next: string | null): void {
  readError = next;
}

export function setAlarmViewProject(project: {
  manifest: { projectId: string; projectRevision: number };
  localization?: { defaultLocale: DisplayLocale };
  alarms?: AlarmSettings;
}): void {
  projectId = project.manifest.projectId;
  projectRevision = project.manifest.projectRevision;
  originalLocale = project.localization?.defaultLocale ?? "ja";
  blinkUnacked = project.alarms?.blinkUnacked === true;
  definitions = project.alarms?.definitions ?? [];
  settings = project.alarms;
}

/** condition の表示状態。$derived・テンプレートの中で読むと snapshot の更新で再評価される。 */
export function alarmViewOf(conditionId: string): AlarmView {
  return alarmConditionView(snapshot, projectId ?? "", conditionId);
}

/** 最新の警報の帯の表示。`locale` が無ければ原文。仕様: docs/design/graphics/alarm-banner.md */
export function alarmBannerViewOf(
  locale: DisplayLocale | null = null,
): AlarmBannerView {
  return alarmBannerView(
    snapshot,
    projectId ?? "",
    override,
    locale,
    settings?.classes ?? [],
  );
}

/**
 * 画面に置く警報の一覧の行と理由。アラーム一覧の窓の「現在」と同じ規則で作る。
 * 仕様: docs/design/graphics/event-list-part.md
 */
export function alarmCurrentListOf(
  locale: DisplayLocale | null = null,
): AlarmListCurrent {
  // 切替の保留など（#480 P6b-5b）は、帯と同じく Engine の状態の代わりに出す。
  if (override)
    return {
      notices: [alarmHeldText(override, locale ?? "ja")],
      engineRow: null,
      rows: [],
      canAck: false,
    };
  return alarmListCurrent(snapshot, {
    feed: true,
    readError,
    projectId: projectId ?? "",
    projectRevision,
    locale,
  });
}

/**
 * 警報の表と区分。アラーム一覧の窓と同じ規則で、適用中の定義に種別があるときだけ出る。
 * 仕様: docs/design/runtime/alarm-labels.md §6.1
 */
export function alarmLabelViewOf(
  locale: DisplayLocale | null = null,
): AlarmLabelView {
  return alarmLabelView(
    snapshot,
    projectId ?? "",
    settings,
    locale,
    originalLocale,
  );
}

/** 適用中の定義が分かっているか。分からない間は、出せる警報も無い。 */
export function alarmViewApplied(): boolean {
  return !!snapshot?.applied;
}

/** Project の表の名前（編集画面の見本）。 */
export function alarmTableName(id: string): string | undefined {
  return settings?.tables?.find((table) => table.id === id)?.name;
}

/**
 * 警報の名前とメッセージの原文の言語。`owner`（無ければ適用中の Project）が、開いている
 * Project でなければ分からない（空）。
 */
export function alarmOriginalLang(
  owner: string | null = snapshot?.applied?.projectId ?? null,
): DisplayLocale | "" {
  return owner !== null && owner === projectId ? originalLocale : "";
}

/** 次にアラーム一覧の窓で開くタブ（`current`・`history` か表の id。押した部品と同じものを見せる）。 */
let nextTab: string | null = null;
export function requestAlarmListTab(tab: string): void {
  nextTab = tab;
}
export function takeAlarmListTab(): string | null {
  const tab = nextTab;
  nextTab = null;
  return tab;
}

export function alarmViewProjectId(): string {
  return projectId ?? "";
}

export function alarmViewBlink(): boolean {
  return blinkUnacked;
}

export function alarmViewDefinitions(): readonly AlarmDefinition[] {
  return definitions;
}

/**
 * 数値の Text が指す警報の定義の状態（`alarmColor`）。定義が無ければ undefined。
 * 仕様: docs/design/graphics/alarm-value-color.md
 */
export function alarmValueColorOf(
  alarmId: string,
  locale: DisplayLocale = "ja",
): AlarmValueColor | undefined {
  const definition = definitions.find((item) => item.id === alarmId);
  return definition
    ? alarmValueColor(
        definition,
        snapshot,
        projectId ?? "",
        blinkUnacked,
        locale,
      )
    : undefined;
}
