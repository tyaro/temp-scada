import { expect, type Page } from "@playwright/test";
import sample from "../../examples/process.project.json" with { type: "json" };
import { openProject } from "./project-files";

// 画面に置く一覧の試験の共用。仕様: docs/design/graphics/event-list-part.md
export const PROJECT = sample.manifest.projectId;
export const START = sample.operatorFrame.startScreenId;
export const LIST = "0199f6aa-0000-7000-8000-00000000e001";

/** alarm-banner.spec.ts と同じく、テスト用のエントリーだけにモックの警報 feed を渡す。 */
export async function mockAlarmEntry(page: Page, setup = "") {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);/;
    expect(original).toMatch(mount);
    const injected = `
      const { createMockAlarmFeed } = await import("/src/lib/mock-alarm-feed.ts");
      const { feed, control } = createMockAlarmFeed();
      window.__bantoAlarmMock = control;
      ${setup}
      mount(App, {target: document.getElementById("app"), props: {get alarmFeed() {return window.__alarmFeed ? window.__alarmFeed() : feed;}, get viewerKey() {return window.__viewer ? window.__viewer() : "";}}});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

export async function openSample(page: Page, project: unknown = sample) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}

/** 開始画面に一覧を 1 つ置いた Project。 */
export function withList(patch: object = {}) {
  const value = structuredClone(sample) as any;
  value.manifest.schemaVersion = value.manifest.minRuntimeVersion = "0.38.0";
  value.localization = { defaultLocale: "ja", locales: ["ja", "en"] };
  value.screens
    .find((screen: { id: string }) => screen.id === START)
    .objects.push({
      id: LIST,
      order: 990,
      x: 40,
      y: 40,
      width: 720,
      height: 200,
      rotation: 0,
      shape: {
        type: "eventList",
        source: "alarmCurrent",
        title: {
          text: "炉の警報",
          textTranslations: { en: "Furnace alarms" },
        },
        columns: ["state", "time", "name", "message"],
        style: { fontSize: 16 },
        ...patch,
      },
    });
  return value;
}

let engineSeq = 0;
/** `unacked` 件の未確認と `acked` 件の確認済み。番号が大きいほど新しい。 */
export function snapshot(
  unacked: number,
  acked: number,
  {
    engineUnavailable = null as string | null,
    unevaluated = {} as Record<string, "normal" | "active">,
  } = {},
) {
  const ids = Array.from({ length: unacked + acked }, (_, index) => ({
    id: `alarm-${index + 1}`,
    seq: index + 1,
    acked: index >= unacked,
  }));
  return {
    monitored: { projectId: PROJECT },
    applied: {
      projectId: PROJECT,
      projectRevision: sample.manifest.projectRevision,
      appliedAtMs: 1,
      displays: Object.fromEntries(
        ids.map(({ id, seq }) => [
          id,
          {
            name: `警報 ${seq}`,
            message: `メッセージ ${seq}`,
            severity: "high",
            limitLabel: null,
          },
        ]),
      ),
    },
    engine: {
      session: { id: "session-1", generation: 1 },
      seq: (engineSeq += 10),
      unavailable: engineUnavailable,
      conditions: Object.fromEntries(
        ids.map(({ id, seq, acked }) => [
          id,
          {
            active: unevaluated[id] !== "normal",
            occurrence: unevaluated[id] === "normal" ? null : `occ-${seq}`,
            recurrence: 0,
            acked,
            timer: null,
            unavailable: unevaluated[id] ? "bad" : null,
            reportedUnavailable: null,
            orderKey: { generation: 1, seq },
            occurredAtMs: Date.UTC(2026, 10, 17, 0, 0, seq),
            observation: null,
          },
        ]),
      ),
    },
    status: "running",
    pendingConditionChanges: false,
    pendingDisplayChanges: false,
    pendingUnknown: false,
    historyWriteFailure: null,
    rereadFailure: null,
  };
}
export const setSnapshot = (page: Page, value: unknown) =>
  page.evaluate(
    (value) => (window as any).__bantoAlarmMock.setSnapshot(value),
    value,
  );

/** 表示プレビューにする。 */
export const preview = (page: Page) =>
  page.getByRole("button", { name: "表示プレビュー", exact: true }).click();
