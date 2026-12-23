import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { mainCanvas } from "./helpers/designer";
import { japaneseIn } from "./helpers/japanese";
import { openProject } from "./helpers/project-files";

// アラーム一覧の窓。仕様: docs/design/graphics/alarm-list.md
test.use({ timezoneId: "Asia/Tokyo" });

const PROJECT = sample.manifest.projectId;
const TEMP = sample.alarms.definitions[0].id;
const PUMP = sample.alarms.definitions[1].id;
const HH = `${TEMP}:hh`;
const H = `${TEMP}:h`;
const START = sample.operatorFrame.startScreenId;
const ALARM_BUTTON = "0199f6ab-0000-7000-8000-000000000990";

/** alarm-banner.spec.ts と同じく、テスト用のエントリーだけにモックの警報 feed を渡す。 */
async function mockAlarmEntry(page: Page) {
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
      mount(App, {target: document.getElementById("app"), props: {alarmFeed: feed}});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

function project() {
  const value = structuredClone(sample) as any;
  value.screens
    .find((screen: { id: string }) => screen.id === START)
    .objects.push({
      id: ALARM_BUTTON,
      order: 990,
      x: 700,
      y: 480,
      width: 140,
      height: 40,
      rotation: 0,
      shape: {
        type: "navButton",
        target: { kind: "alarmList" },
        label: "警報一覧",
        fontSize: 16,
        fill: "#334155",
        textColor: "#f8fafc",
      },
    });
  return value;
}

async function openSample(page: Page) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project())),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}

type Condition = {
  active?: boolean;
  acked?: boolean;
  unavailable?: string | null;
  seq?: number;
  recurrence?: number;
};
function condition({
  active = false,
  acked = true,
  unavailable = null,
  seq = 0,
  recurrence = 0,
}: Condition) {
  const live = active || !acked;
  return {
    active,
    occurrence: live ? `occ-${seq}` : null,
    recurrence,
    acked,
    timer: null,
    unavailable,
    reportedUnavailable: unavailable,
    orderKey: live ? { generation: 1, seq } : null,
    occurredAtMs: live ? Date.UTC(2026, 10, 17, 0, 0, seq) : null,
    observation: null,
  };
}
const display = (name: string, message: string, severity: string) => ({
  name,
  message,
  severity,
  limitLabel: null,
});
let engineSeq = 0;
function snapshot(
  conditions: Record<string, Condition>,
  {
    engineUnavailable = null as string | null,
    projectRevision = sample.manifest.projectRevision,
    buzzer = "quiet" as "ringing" | "silenced" | "quiet",
  } = {},
) {
  return {
    monitored: { projectId: PROJECT },
    applied: {
      projectId: PROJECT,
      projectRevision,
      appliedAtMs: 1,
      displays: {
        [HH]: display("T-01 温度 HH", "温度 異常高", "high"),
        [H]: display("T-01 温度 H", "温度 高", "medium"),
        [PUMP]: display("P-01 停止", "ポンプ停止", "low"),
      },
    },
    engine: {
      session: { id: "session-1", generation: 1 },
      // 画面の mirror は古い連番の snapshot を捨てるので、取り直すたびに進める。
      seq: (engineSeq += 10),
      unavailable: engineUnavailable,
      conditions: Object.fromEntries(
        Object.entries(conditions).map(([id, value]) => [id, condition(value)]),
      ),
    },
    status: "running",
    pendingConditionChanges: false,
    pendingDisplayChanges: false,
    pendingUnknown: false,
    historyWriteFailure: null,
    rereadFailure: null,
    buzzer,
  };
}
const setSnapshot = (page: Page, value: unknown, notify = true) =>
  page.evaluate(
    ([value, notify]) =>
      (window as any).__bantoAlarmMock.setSnapshot(value, { notify }),
    [value, notify] as const,
  );
const dialog = (page: Page) =>
  page.getByRole("dialog", { name: /^(アラーム一覧|Alarm list)$/ });
const row = (page: Page, id: string) =>
  dialog(page).locator(`[data-alarm-row="${id}"]`);

test("the alarm list shows the current alarms and acknowledges the rounds it shows", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  await setSnapshot(
    page,
    snapshot({
      [HH]: { active: true, acked: true, seq: 5 },
      [H]: { active: false, acked: false, seq: 2 },
      [PUMP]: { active: true, acked: false, seq: 1, recurrence: 2 },
    }),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();

  // 未確認を上に（severity → 新しい順）、状態は文字で分ける。
  const rows = dialog(page).locator("[data-alarm-row]");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toHaveAttribute("data-alarm-row", H);
  await expect(rows.nth(1)).toHaveAttribute("data-alarm-row", PUMP);
  await expect(rows.nth(2)).toHaveAttribute("data-alarm-row", HH);
  await expect(row(page, H)).toContainText("復帰・未確認");
  await expect(row(page, PUMP)).toContainText("未確認（発生中）");
  await expect(row(page, HH)).toContainText("発生中");
  await expect(row(page, HH).getByRole("checkbox")).toBeDisabled();

  // 選んで ACK: 見ている回 (conditionId, occurrence, recurrence) を送る。
  await row(page, PUMP).getByRole("checkbox").check();
  await dialog(page)
    .getByRole("button", { name: "選んだ警報を ACK", exact: true })
    .click();
  await expect(row(page, PUMP)).toContainText("発生中");
  await expect(row(page, PUMP).locator("[data-alarm-row-result]")).toHaveText(
    "受理",
  );
  expect(
    await page.evaluate(() => (window as any).__bantoAlarmMock.ackRequests()),
  ).toEqual([[{ conditionId: PUMP, occurrence: "occ-1", recurrence: 2 }]]);

  // 画面が古い回を見ているあいだに再発生 → 「別の回」で最新を取り直す。
  await setSnapshot(
    page,
    snapshot({
      [HH]: { active: true, acked: true, seq: 5 },
      [H]: { active: true, acked: false, seq: 7, recurrence: 1 },
      [PUMP]: { active: true, acked: true, seq: 1, recurrence: 2 },
    }),
    false,
  );
  await dialog(page)
    .getByRole("button", { name: "すべて ACK", exact: true })
    .click();
  await expect(row(page, H).locator("[data-alarm-row-result]")).toHaveText(
    "別の回（最新の回を表示しています）",
  );
  await expect(row(page, H)).toContainText("未確認（発生中）");
  await expect(row(page, H)).toContainText("11/17 09:00:07");

  // すべて ACK は画面の最新の未確認の回だけを送る。
  await dialog(page)
    .getByRole("button", { name: "すべて ACK", exact: true })
    .click();
  await expect(row(page, H).locator("[data-alarm-row-result]")).toHaveText(
    "受理",
  );
  const requests = await page.evaluate(() =>
    (window as any).__bantoAlarmMock.ackRequests(),
  );
  expect(requests.slice(1)).toEqual([
    [{ conditionId: H, occurrence: "occ-2", recurrence: 0 }],
    [{ conditionId: H, occurrence: "occ-7", recurrence: 1 }],
  ]);
  await expect(
    dialog(page).getByRole("button", { name: "すべて ACK", exact: true }),
  ).toBeDisabled();

  // 要求ごと拒まれたら理由を出す。
  await page.evaluate(() =>
    (window as any).__bantoAlarmMock.refuseAck("forbidden"),
  );
  await setSnapshot(
    page,
    snapshot({ [PUMP]: { active: true, acked: false, seq: 9 } }),
  );
  await dialog(page)
    .getByRole("button", { name: "すべて ACK", exact: true })
    .click();
  await expect(dialog(page).getByRole("alert")).toHaveText(
    "ACK は管理者または編集者が行えます。",
  );
});

test("a selected row that reoccurs is no longer selected and is not acknowledged", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  await setSnapshot(
    page,
    snapshot({ [PUMP]: { active: true, acked: false, seq: 1, recurrence: 2 } }),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const checkbox = row(page, PUMP).getByRole("checkbox");
  await checkbox.check();
  const ackSelected = dialog(page).getByRole("button", {
    name: "選んだ警報を ACK",
    exact: true,
  });
  await expect(ackSelected).toBeEnabled();
  // 選んだ後に再発生した（recurrence 3）: 選んだ回ではないので外れ、送らない。
  await setSnapshot(
    page,
    snapshot({ [PUMP]: { active: true, acked: false, seq: 1, recurrence: 3 } }),
  );
  await expect(checkbox).not.toBeChecked();
  await expect(ackSelected).toBeDisabled();
  expect(
    await page.evaluate(() => (window as any).__bantoAlarmMock.ackRequests()),
  ).toEqual([]);
});

test("the history is dropped when the monitored Project changes", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  const event = (seq: number, name: string) => ({
    seq,
    sessionId: "session-1",
    event: {
      atMs: Date.UTC(2026, 10, 17, 0, 0, seq),
      conditionId: HH,
      kind: "occurred",
      detail: { occurrence: "occ", recurrence: 0, judgement: null },
    },
    display: { ...display(name, "", "high"), limitLabel: "HH" },
  });
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(1, "Project A の警報")],
  );
  await setSnapshot(page, snapshot({}));
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await dialog(page).getByRole("tab", { name: "履歴" }).click();
  const history = dialog(page).getByRole("table", { name: "警報の履歴" });
  await expect(history).toContainText("Project A の警報");

  // 監視が別の Project に切り替わった: 前の行を捨て、新しい照会先で取り直す。
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(1, "Project B の警報")],
  );
  await setSnapshot(page, {
    ...snapshot({}),
    monitored: { projectId: "other-project" },
  });
  await expect(history).toContainText("Project B の警報");
  await expect(history).not.toContainText("Project A の警報");
  const queries = await page.evaluate(() =>
    (window as any).__bantoAlarmMock.historyQueries(),
  );
  expect(queries.map((q: { beforeSeq: number | null }) => q.beforeSeq)).toEqual(
    [null, null],
  );

  // 照会の途中で監視が切り替わった: 古い応答は採らず、終わってから新しい照会先で取る。
  await page.evaluate(() => (window as any).__bantoAlarmMock.holdHistory());
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(1, "Project C の警報")],
  );
  await setSnapshot(page, {
    ...snapshot({}),
    monitored: { projectId: "third-project" },
  });
  await expect
    .poll(() =>
      page.evaluate(
        () => (window as any).__bantoAlarmMock.historyQueries().length,
      ),
    )
    .toBe(3);
  await setSnapshot(page, {
    ...snapshot({}),
    monitored: { projectId: "fourth-project" },
  });
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(1, "Project D の警報")],
  );
  await page.evaluate(() => (window as any).__bantoAlarmMock.releaseHistory());
  await expect(history).toContainText("Project D の警報");
  await expect
    .poll(() =>
      page.evaluate(
        () => (window as any).__bantoAlarmMock.historyQueries().length,
      ),
    )
    .toBe(4);

  // 窓を閉じている間に切り替わった: 履歴タブのまま開き直すと新しい照会先で取る。
  await dialog(page)
    .getByRole("button", { name: "閉じる", exact: true })
    .click();
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(1, "Project E の警報")],
  );
  await setSnapshot(page, {
    ...snapshot({}),
    monitored: { projectId: "fifth-project" },
  });
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(history).toContainText("Project E の警報");
  await expect(history).not.toContainText("Project D の警報");
  // 同じ Project のまま閉じた間の発報も、古い照会の応答と混ぜない。
  await page.evaluate(() => (window as any).__bantoAlarmMock.holdHistory());
  await dialog(page).getByRole("button", { name: "照会", exact: true }).click();
  await expect
    .poll(() =>
      page.evaluate(
        () => (window as any).__bantoAlarmMock.historyQueries().length,
      ),
    )
    .toBe(6);
  await dialog(page)
    .getByRole("button", { name: "閉じる", exact: true })
    .click();
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    [event(2, "閉じていた間の警報")],
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(history).not.toContainText("Project E の警報");
  await page.evaluate(() => (window as any).__bantoAlarmMock.releaseHistory());
  await expect(history).toContainText("閉じていた間の警報");
  expect(
    await page.evaluate(
      () => (window as any).__bantoAlarmMock.historyQueries().length,
    ),
  ).toBe(7);
});

test("the alarm list explains why it cannot monitor and filters unavailable conditions", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const notices = dialog(page).locator("[data-alarm-list-notice]");
  await expect(notices).toHaveText([
    "警報の Engine が動いていません（未適用）",
  ]);

  // Engine 単位の評価不能: 先頭に理由の行、Normal で評価不能なだけの condition は並べない。
  await setSnapshot(
    page,
    snapshot(
      {
        [PUMP]: { active: true, acked: false, seq: 1 },
        [H]: { unavailable: "stale" },
      },
      { engineUnavailable: "disconnected", projectRevision: 9 },
    ),
  );
  await expect(dialog(page).locator("[data-alarm-engine-row]")).toHaveText(
    "監視できていません（未接続）",
  );
  await expect(dialog(page).locator("[data-alarm-row]")).toHaveCount(1);
  await expect(notices).toHaveText([
    /編集中の Project（revision 1）と適用中の定義（revision 9）が違います/,
  ]);

  // condition 単位の評価不能は別の列に理由を出し、「評価不能だけ」で絞り込める。
  await setSnapshot(
    page,
    snapshot({
      [PUMP]: { active: true, acked: false, seq: 1 },
      [H]: { unavailable: "stale" },
    }),
  );
  await expect(dialog(page).locator("[data-alarm-row]")).toHaveCount(2);
  await expect(row(page, H)).toContainText("更新停止");
  await dialog(page)
    .getByRole("combobox", { name: "アラーム一覧の絞り込み" })
    .selectOption("unavailable");
  await expect(dialog(page).locator("[data-alarm-row]")).toHaveCount(1);
  await expect(row(page, H)).toContainText("正常");

  // 履歴に書けないあいだは ACK できない。
  await setSnapshot(page, {
    ...snapshot({ [PUMP]: { active: true, acked: false, seq: 1 } }),
    historyWriteFailure: { sinceWallMs: 1, unrecordedEvents: 3 },
  });
  await expect(notices.first()).toHaveText(/^履歴に書けません（未記録 3 件）/);
  await expect(
    dialog(page).getByRole("button", { name: "すべて ACK", exact: true }),
  ).toBeDisabled();
});

test("the history tab queries alarm events newest first and continues with the cursor", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  const at = (second: number) => Date.UTC(2026, 10, 17, 0, 0, second);
  const events = Array.from({ length: 105 }, (_, index) => ({
    seq: index + 1,
    sessionId: "session-1",
    event: {
      atMs: at(index % 60),
      conditionId: HH,
      kind: index === 104 ? "occurred" : "returned",
      detail: {
        occurrence: "occ",
        recurrence: 0,
        judgement: {
          limit: 120,
          value: 125.5,
          sourceTimestampMs: at(3),
        },
      },
    },
    display: {
      ...display("T-01 温度 HH", "温度 異常高", "high"),
      limitLabel: "HH",
    },
  }));
  await page.evaluate(
    (events) => (window as any).__bantoAlarmMock.setHistory(events),
    events,
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await dialog(page).getByRole("tab", { name: "履歴" }).click();
  const history = dialog(page).getByRole("table", { name: "警報の履歴" });
  const rows = history.locator("[data-alarm-event]");
  await expect(rows).toHaveCount(100);
  await expect(rows.first()).toHaveAttribute("data-alarm-event", "105");
  await expect(rows.first()).toContainText("発生");
  await expect(rows.first()).toContainText("120");
  await expect(rows.first()).toContainText("125.5");
  await expect(rows.first()).toContainText("11/17 09:00:03");
  // 入力欄を変えただけでは、続きは最後に照会した条件で取る。
  await dialog(page).getByLabel("種類").selectOption("occurred");
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();
  await expect(rows).toHaveCount(105);
  await expect(
    dialog(page).getByRole("button", { name: "続きを読む" }),
  ).toHaveCount(0);

  // 種類で絞る（選択済みの種類で照会する）。
  await dialog(page).getByRole("button", { name: "照会" }).click();
  await expect(rows).toHaveCount(1);
  const queries = await page.evaluate(() =>
    (window as any).__bantoAlarmMock.historyQueries(),
  );
  expect(queries.map((q: { beforeSeq: number | null }) => q.beforeSeq)).toEqual(
    [null, 6, null],
  );
  expect(queries[1].kind ?? null).toBeNull();
  expect(queries[2].kind).toBe("occurred");
});

test("a nav button and the operator view open the alarm list", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  // プレビューの画面切替ボタンで開く。
  await mainCanvas(page)
    .getByRole("button", { name: "警報一覧：アラーム一覧を開く" })
    .click();
  await expect(dialog(page)).toBeVisible();
  await dialog(page)
    .getByRole("button", { name: "閉じる", exact: true })
    .click();
  await expect(dialog(page)).toHaveCount(0);

  // 運転表示の中でも、ボタンとバーから開く（運転表示の中に描く）。
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  await view
    .locator('[data-operator-region="main"]')
    .getByRole("button", { name: "警報一覧：アラーム一覧を開く" })
    .click();
  await expect(
    view.getByRole("dialog", { name: "アラーム一覧" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await expect(view).toBeVisible();
  await view.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(
    view.getByRole("dialog", { name: "アラーム一覧" }),
  ).toBeVisible();
});

const HEADER_BUZZER = "0199f200-0000-7000-8000-000000000217";
const silences = (page: Page) =>
  page.evaluate(() => (window as any).__bantoAlarmMock.silenceRequests());

test("the header's buzzer button and the alarm list silence the buzzer without ACK", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  await setSnapshot(
    page,
    snapshot(
      { [PUMP]: { active: true, acked: false, seq: 1 } },
      { buzzer: "ringing" },
    ),
  );
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  const header = view.locator('[data-operator-region="header"]');
  // ヘッダーの例: 最新の警報の帯と、アラーム一覧・ブザー停止のボタン。
  await expect(header.locator("[data-alarm-banner-main]")).toContainText(
    "ポンプ停止",
  );
  await header
    .getByRole("button", { name: "ブザー停止：ブザーを止める" })
    .click();
  await expect.poll(() => silences(page)).toBe(1);

  await header
    .getByRole("button", { name: "アラーム一覧：アラーム一覧を開く" })
    .click();
  const list = view.getByRole("dialog", { name: "アラーム一覧" });
  await expect(list.locator("[data-alarm-buzzer]")).toHaveText(
    "ブザー: 停止中（新しい警報・再発生でまた鳴ります）",
  );
  // 停止は ACK ではない: 未確認の行はそのまま残る。
  await expect(list.locator(`[data-alarm-row="${PUMP}"]`)).toContainText(
    "未確認",
  );
  await setSnapshot(
    page,
    snapshot(
      { [PUMP]: { active: true, acked: false, seq: 2 } },
      { buzzer: "ringing" },
    ),
  );
  await expect(list.locator("[data-alarm-buzzer]")).toHaveText(
    "ブザー: 鳴っています",
  );
  await list.getByRole("button", { name: "ブザー停止", exact: true }).click();
  await expect.poll(() => silences(page)).toBe(2);
  await expect(list.locator("[data-alarm-buzzer]")).toContainText("停止中");
  expect(
    await page.evaluate(() => (window as any).__bantoAlarmMock.ackRequests()),
  ).toEqual([]);
});

test("without an alarm host the buzzer buttons cannot be pressed", async ({
  page,
}) => {
  await openSample(page);
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  const header = view.locator('[data-operator-region="header"]');
  await expect(
    header.locator(`[data-object-id="${HEADER_BUZZER}"] [data-nav-button]`),
  ).toHaveAttribute("data-nav-disabled", "true");
  await expect(
    header.getByRole("button", { name: "ブザー停止：ブザーを止める" }),
  ).toHaveCount(0);
  await header
    .getByRole("button", { name: "アラーム一覧：アラーム一覧を開く" })
    .click();
  const list = view.getByRole("dialog", { name: "アラーム一覧" });
  await expect(list.locator("[data-alarm-buzzer]")).toHaveText(
    "ブザー: この版では鳴らしません",
  );
  await expect(
    list.getByRole("button", { name: "ブザー停止", exact: true }),
  ).toBeDisabled();
});

test("the banner is told in English only when its name and message both are (#607)", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  const base = snapshot({ [HH]: { active: true, acked: false, seq: 1 } });
  const show = (texts: object | undefined, message?: string) =>
    setSnapshot(page, {
      ...base,
      applied: {
        ...base.applied,
        displays: {
          ...base.applied.displays,
          [HH]: {
            ...base.applied.displays[HH],
            ...(message === undefined ? {} : { message }),
          },
        },
        ...(texts ? { texts: { [HH]: { en: texts } } } : {}),
      },
    });
  await show({ name: "Temperature", message: "Too hot" });
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語").selectOption("en");
  const banner = page
    .getByRole("group", { name: /^(運転表示ヘッダー|Operator header)/ })
    .locator("[data-alarm-banner]");
  /** 継承も含めて、読み上げに効く言語。 */
  const languages = () =>
    banner.evaluate((g) =>
      [g, g.querySelector("[data-alarm-banner-main]")!].map((e) =>
        e.closest("[lang]")?.getAttribute("lang"),
      ),
    );
  const label = (text: RegExp) =>
    expect(banner).toHaveAttribute("aria-label", text);

  await label(/ Temperature Too hot \/ /);
  expect(await languages()).toEqual(["en", "en"]);
  // 片方だけの訳: 原文が混ざるので、原文の言語のまま。
  await show({ name: "Temperature" });
  await label(/ Temperature 温度 異常高 \/ /);
  expect(await languages()).toEqual(["ja", "ja"]);
  await show({ message: "Too hot" });
  await label(/ T-01 温度 HH Too hot \/ /);
  expect(await languages()).toEqual(["ja", "ja"]);
  // メッセージが空なら、名前の訳だけで足りる。
  await show({ name: "Temperature" }, "");
  await label(/ Temperature \/ /);
  expect(await languages()).toEqual(["en", "en"]);
  // 訳を消した。件数は固定の文なので英語のまま。
  await show(undefined);
  await label(/ T-01 温度 HH 温度 異常高 \/ /);
  expect(await languages()).toEqual(["ja", "ja"]);
  await expect(banner.locator("[data-alarm-banner-count]")).toHaveAttribute(
    "lang",
    "en",
  );
});

test("the terminal's own alarms show the applied translations and ACK the same round (#607)", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  const translated = snapshot({
    [HH]: { active: true, acked: false, seq: 1 },
    [H]: { active: true, acked: false, seq: 2 },
  });
  await setSnapshot(page, {
    ...translated,
    applied: {
      ...translated.applied,
      texts: {
        [HH]: { en: { name: "Temperature", message: "Too hot" } },
        [H]: { en: { name: "Temperature", message: "Temperature H" } },
      },
    },
  });
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const banner = page
    .getByRole("group", { name: /^(運転表示ヘッダー|Operator header)/ })
    .locator("[data-alarm-banner]");
  await expect(banner).toHaveAttribute("aria-label", /温度 異常高/);

  await page.getByLabel("表示言語").selectOption("en");
  await expect(banner).toHaveAttribute(
    "aria-label",
    /^Latest alarm: .+ Temperature Too hot \/ Alarms: 2 \(unacked: 2\)$/,
  );
  await expect(banner).toHaveAttribute("lang", "en");
  await expect(banner.locator("[data-alarm-banner-count]")).toHaveText(
    "Alarms: 2 (unacked: 2)",
  );
  await page
    .getByRole("button", { name: /^(アラーム一覧|Alarm list)$/ })
    .last()
    .click();
  await expect(row(page, HH).locator('td[lang="en"]')).toHaveText([
    "Temperature",
    "Too hot",
  ]);
  await expect(row(page, H).locator('td[lang="en"]')).toHaveText([
    "Temperature",
    "Temperature H",
  ]);
  await expect(dialog(page)).toHaveAttribute("aria-label", "Alarm list");
  await expect(row(page, HH).locator(".state")).toHaveText(
    "active, unacknowledged",
  );
  await row(page, HH)
    .getByRole("checkbox", { name: "Select Temperature", exact: true })
    .check();
  await dialog(page)
    .getByRole("button", { name: "ACK selected", exact: true })
    .click();
  await expect(row(page, HH).locator("[data-alarm-row-result]")).toHaveText(
    "Accepted",
  );
  await expect(dialog(page).getByLabel("ACK result")).toHaveText(
    "Temperature: Accepted",
  );
  expect(await japaneseIn(dialog(page))).toEqual([]);
  expect(
    await page.evaluate(() => (window as any).__bantoAlarmMock.ackRequests()),
  ).toEqual([[{ conditionId: HH, occurrence: "occ-1", recurrence: 0 }]]);

  // 閉じて、日本語に戻して開けば日本語。
  await dialog(page)
    .getByRole("button", { name: "Close", exact: true })
    .click();
  await page.getByLabel("Display language").selectOption("ja");
  await page
    .getByRole("button", { name: "アラーム一覧", exact: true })
    .last()
    .click();
  await expect(dialog(page)).toHaveAttribute("aria-label", "アラーム一覧");
  await expect(row(page, HH).locator('td[lang="ja"]')).toHaveText([
    "T-01 温度 HH",
    "温度 異常高",
  ]);
  await expect(
    dialog(page).getByRole("button", { name: "選んだ警報を ACK", exact: true }),
  ).toBeVisible();
});
