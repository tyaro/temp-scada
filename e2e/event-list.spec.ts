import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { mainCanvas, selectPanel } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面に置く警報の一覧。仕様: docs/design/graphics/event-list-part.md
// 時刻はローカル時刻で出すので、タイムゾーンを固定する。
test.use({ timezoneId: "Asia/Tokyo" });

const PROJECT = sample.manifest.projectId;
const START = sample.operatorFrame.startScreenId;
const LIST = "0199f6aa-0000-7000-8000-00000000e001";

/** alarm-banner.spec.ts と同じく、テスト用のエントリーだけにモックの警報 feed を渡す。 */
async function mockAlarmEntry(page: Page, setup = "") {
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
      mount(App, {target: document.getElementById("app"), props: {get alarmFeed() {return window.__alarmFeed ? window.__alarmFeed() : feed;}}});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

async function openSample(page: Page, project: unknown = sample) {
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
function withList(patch: object = {}) {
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
function snapshot(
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
const setSnapshot = (page: Page, value: unknown) =>
  page.evaluate(
    (value) => (window as any).__bantoAlarmMock.setSnapshot(value),
    value,
  );

test("the list is added with sample rows, and its title, columns and size are edited", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page);
  await setSnapshot(page, snapshot(1, 0));
  await selectPanel(page, "部品");
  const palette = page.getByRole("region", {
    name: "部品パレット",
    exact: true,
  });
  await palette.getByRole("searchbox", { name: "部品を検索" }).fill("サマリ");
  await palette
    .getByRole("button", { name: "警報の一覧を追加", exact: true })
    .click();
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list).toHaveCount(1);
  // 編集中は見本で、実際の警報は出さない。
  await expect(list.locator("[data-event-list-sample]")).toHaveText("見本");
  await expect(list.locator("[data-alarm-row]")).toHaveCount(3);
  await expect(list).not.toContainText("メッセージ 1");
  // 選択と ACK は形だけで、押せない。
  await expect(list.locator("[data-event-list-ack]")).toBeDisabled();
  await expect(list.getByRole("checkbox")).toHaveCount(3);
  await expect(list.getByRole("checkbox").first()).toBeDisabled();
  await expect(list.locator("[data-event-list-title]")).toHaveText(
    "警報の一覧",
  );

  const form = page.locator('form[data-editor-form="object"]');
  await expect(form.getByLabel("色", { exact: true })).toHaveCount(0);
  await form.getByLabel("警報の一覧の見出し", { exact: true }).fill("炉の警報");
  await form.getByLabel("警報の一覧の文字サイズ", { exact: true }).fill("20");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(list.locator("[data-event-list-title]")).toHaveText("炉の警報");
  await expect(list).toHaveCSS("font-size", "20px");

  const columns = page.getByRole("group", { name: "表の列", exact: true });
  await expect(
    columns.getByRole("button", { name: "「名前」の列を外す" }),
  ).toBeDisabled();
  await columns.getByRole("button", { name: "「重要度」の列を外す" }).click();
  await columns.getByLabel("足す列").selectOption("limit");
  await columns.getByRole("button", { name: "「限界」を左の列へ" }).click();
  await expect(list.getByRole("columnheader")).toHaveText([
    "選択",
    "状態",
    "発生",
    "名前",
    "限界",
    "メッセージ",
  ]);

  // ACK を切ると、選択の欄とボタンが消える。
  const allow = page.getByRole("checkbox", {
    name: "選んだ警報を ACK できるようにする",
  });
  await expect(allow).toBeChecked();
  await allow.uncheck();
  await expect(list.getByRole("checkbox")).toHaveCount(0);
  await expect(list.locator("[data-event-list-ack]")).toHaveCount(0);

  // 一覧の上を押しても部品を選べる（表は操作を受けない）。
  await mainCanvas(page).press("Escape");
  await list.click({ force: true });
  await expect(columns).toBeVisible();
});

test("the preview lists the live alarms, tells what is outside the frame and opens the list", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList());
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const list = mainCanvas(page).locator("[data-event-list]");
  // モックの既定は未適用。警報が無いとは言わない。
  await expect(list.locator("[data-event-list-notice]")).toContainText(
    "動いていません",
  );
  await expect(list).not.toContainText("出ている警報はありません");
  await expect(list.locator("[data-event-list-count]")).toHaveCount(0);

  await setSnapshot(page, snapshot(0, 0));
  await expect(list).toContainText("出ている警報はありません");
  await expect(list.locator("[data-event-list-count]")).toHaveText(
    "警報 0 件（未確認 0 件）",
  );

  await setSnapshot(page, snapshot(12, 3));
  const rows = list.locator("[data-alarm-row]");
  await expect(rows).toHaveCount(15);
  await expect(rows.first()).toContainText("警報 12");
  await expect(rows.last()).toContainText("警報 13");
  await expect(list.locator("[data-event-list-count]")).toHaveText(
    "警報 15 件（未確認 12 件）",
  );
  const outside = list.locator("[data-event-list-outside]");
  await expect(outside).toHaveText(/^枠の外に未確認 \d+ 件$/);
  // 末尾まで送ると、枠の上に隠れた未確認を数える。
  const scroller = list.getByRole("group", { name: "現在の警報" });
  await scroller.evaluate((node) => node.scrollTo(0, node.scrollHeight));
  await expect(outside).toHaveText(/^枠の外に未確認 (9|10|11|12) 件$/);
  // 確認済みだけなら出さない。
  await setSnapshot(page, snapshot(0, 15));
  await expect(outside).toHaveCount(0);

  // 履歴に書けないなどの注意だけなら、行と件数はそのまま出す。
  await setSnapshot(page, {
    ...snapshot(1, 0),
    historyWriteFailure: { unrecordedEvents: 2 },
  });
  await expect(list.locator("[data-event-list-notice]")).toHaveCount(1);
  await expect(list.locator("[data-event-list-count]")).toHaveText(
    "警報 1 件（未確認 1 件）",
  );

  // 監視できていない間は件数を言わず、理由を行で出す。
  await setSnapshot(page, snapshot(2, 0, { engineUnavailable: "stale" }));
  await expect(list.locator("[data-event-list-engine]")).toContainText(
    "監視できていません",
  );
  await expect(list.locator("[data-event-list-count]")).toHaveCount(0);

  await list.getByRole("button", { name: "一覧を開く" }).click();
  await expect(
    page.getByRole("dialog", { name: "アラーム一覧" }),
  ).toBeVisible();
});

test("the operator view shows the title and the headings in its language", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList({ ack: true }));
  await setSnapshot(page, snapshot(1, 0));
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語").selectOption("en");
  const list = page.locator('[data-operator-region="main"] [data-event-list]');
  await expect(list.locator("[data-event-list-title]")).toHaveText(
    "Furnace alarms",
  );
  await expect(list.locator("[data-event-list-title]")).toHaveAttribute(
    "lang",
    "en",
  );
  await expect(list.getByRole("columnheader").nth(1)).toHaveText("State");
  // 訳の無い名前は原文で、その言語を付ける。
  await expect(
    list.locator("[data-alarm-row] td").filter({ hasText: /^警報 1$/ }),
  ).toHaveAttribute("lang", "ja");
  await list.getByRole("checkbox").check();
  await list.getByRole("button", { name: "ACK 1 selected" }).click();
  await expect(list.locator("[data-alarm-row]")).toHaveAttribute(
    "data-alarm-state",
    "activeAcked",
  );
  await list.getByRole("button", { name: "Open list" }).click();
  await expect(page.getByRole("dialog", { name: "Alarm list" })).toBeVisible();
});

const preview = (page: Page) =>
  page.getByRole("button", { name: "表示プレビュー", exact: true }).click();
/** 枠（一覧の部品）の中に、欠けずに入っている。 */
async function expectInside(list: Locator, selector: string) {
  const inside = await list.evaluate((root, selector) => {
    const frame = root.getBoundingClientRect();
    const target = root.querySelector(selector);
    if (!target) return "missing";
    const range = document.createRange();
    range.selectNodeContents(target);
    const box = range.getBoundingClientRect();
    return (
      box.width > 0 &&
      box.left >= frame.left - 1 &&
      box.right <= frame.right + 1 &&
      box.top >= frame.top - 1 &&
      box.bottom <= frame.bottom + 1
    );
  }, selector);
  expect(inside, selector).toBe(true);
}

test("a failed read hides the stale rows and the count", async ({ page }) => {
  await mockAlarmEntry(page);
  await openSample(page, withList());
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  const refuse = (reason: string | null) =>
    page.evaluate(
      (reason) => (window as any).__bantoAlarmMock.refuseSnapshot(reason),
      reason,
    );
  await setSnapshot(page, snapshot(0, 0));
  await expect(list).toContainText("出ている警報はありません");
  await refuse("offline");
  await expect(list.locator("[data-event-list-notice]")).toContainText(
    "警報の状態を取得できません",
  );
  await expect(list).not.toContainText("出ている警報はありません");
  await expect(list.locator("[data-event-list-count]")).toHaveCount(0);
  await refuse(null);
  await expect(list).toContainText("出ている警報はありません");
});

test("a condition that cannot be evaluated is told without its column", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList());
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  const state = (id: string) =>
    list.locator(`[data-alarm-row="${id}"] td`).first();
  await setSnapshot(
    page,
    snapshot(0, 2, {
      unevaluated: { "alarm-1": "normal", "alarm-2": "active" },
    }),
  );
  await expect(list.locator("[data-event-list-count]")).toHaveText(
    "警報 1 件（未確認 0 件）",
  );
  await expect(list.locator("[data-event-list-unevaluated]")).toHaveText(
    "評価不能 2 件",
  );
  await expect(state("alarm-1").locator("[data-row-unavailable]")).toHaveText(
    /\S/,
  );
  await expect(state("alarm-1")).not.toContainText("正常");
  await expect(state("alarm-2")).toContainText("発生中 / ");
  await expect(state("alarm-2").locator("[data-row-unavailable]")).toHaveText(
    /\S/,
  );
});

test("a stopped engine stays in sight while the list is scrolled down", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList());
  await preview(page);
  await setSnapshot(page, snapshot(3, 30));
  const list = mainCanvas(page).locator("[data-event-list]");
  const scroller = list.getByRole("group", { name: "現在の警報" });
  await scroller.evaluate((node) => node.scrollTo(0, node.scrollHeight));
  await setSnapshot(page, snapshot(3, 30, { engineUnavailable: "stale" }));
  await expect(list.locator("[data-event-list-engine]")).toContainText(
    "監視できていません",
  );
  await expectInside(list, "[data-event-list-engine]");
  await expect(list.locator("[data-event-list-last]")).toHaveText(
    "最後に取得した件数:",
  );
  // 送った位置は変わらない。
  expect(await scroller.evaluate((node) => node.scrollTop)).toBeGreaterThan(
    100,
  );
  await setSnapshot(page, snapshot(3, 30));
  await expect(list.locator("[data-event-list-engine]")).toHaveCount(0);
  await expect(list.locator("[data-event-list-count]")).toHaveCount(1);
});

/** 見えている文字の大きさ（画面の単位）の最小。 */
const smallestFont = (list: Locator) =>
  list.evaluate((root) =>
    Math.min(
      ...[...root.querySelectorAll<HTMLElement>("span, p, button")]
        .filter((node) => node.offsetHeight > 0)
        .map((node) => parseFloat(getComputedStyle(node).fontSize)),
    ),
  );

for (const { name, width, height, fontSize, locale, shows } of [
  { name: "narrow", width: 250, height: 200, fontSize: 14, shows: "table" },
  { name: "short", width: 600, height: 48, fontSize: 14, shows: "counts" },
  { name: "large", width: 300, height: 120, fontSize: 48, shows: "counts" },
  { name: "tiny", width: 120, height: 20, fontSize: 14, shows: "brief" },
  { name: "huge text", width: 200, height: 40, fontSize: 512, shows: "brief" },
  {
    name: "English",
    width: 250,
    height: 120,
    fontSize: 20,
    locale: "en",
    shows: "counts",
  },
  {
    name: "tiny English",
    width: 120,
    height: 20,
    fontSize: 14,
    locale: "en",
    shows: "brief",
  },
] as {
  name: string;
  width: number;
  height: number;
  fontSize: number;
  locale?: "en";
  shows: "table" | "counts" | "brief";
}[])
  test(`the warnings stay readable in a small frame: ${name}`, async ({
    page,
  }) => {
    await mockAlarmEntry(page);
    const project = withList({ style: { fontSize } });
    // 表示の言語は、原文の言語を替えずに運転表示で選ぶ。
    const object = project.screens
      .find((screen: { id: string }) => screen.id === START)
      .objects.at(-1);
    Object.assign(object, { width, height });
    await openSample(page, project);
    await preview(page);
    if (locale) {
      await page.getByRole("button", { name: "運転表示", exact: true }).click();
      await page.getByLabel("表示言語").selectOption(locale);
    }
    const list = page.locator(
      locale
        ? '[data-operator-region="main"] [data-event-list]'
        : "[data-event-list]",
    );
    const inside = (selector: string) => expectInside(list, selector);
    await setSnapshot(
      page,
      snapshot(12, 3, { unevaluated: { "alarm-3": "active" } }),
    );
    const brief = list.locator("[data-event-list-brief]");
    if (shows === "brief") {
      await expect(brief).toHaveText(locale ? "Unacknowledged" : "未確認あり");
      await expect(brief).toBeVisible();
      await inside("[data-event-list-brief]");
      await expect(list.locator("[data-event-list-count]")).toBeHidden();
    } else {
      await expect(brief).toBeHidden();
      await expect(list.locator("[data-event-list-outside]")).toHaveText(
        locale ? /12/ : /^枠の外に未確認 \d+ 件$/,
      );
      for (const selector of [
        "[data-event-list-count]",
        "[data-event-list-unevaluated]",
        "[data-event-list-outside]",
        "button",
      ])
        await inside(selector);
      const cramped = list.locator("[data-event-list-cramped]");
      if (shows === "table") await expect(cramped).toBeHidden();
      else await expect(cramped).toBeVisible();
    }
    // 枠に合わせて縮めても、10 より小さくしない。
    expect(await smallestFont(list)).toBeGreaterThanOrEqual(10);

    await setSnapshot(page, snapshot(12, 3, { engineUnavailable: "stale" }));
    if (shows === "brief") {
      await expect(brief).toHaveText(
        locale ? "Not monitored" : "監視できません",
      );
      await inside("[data-event-list-brief]");
    } else if (await brief.isHidden()) {
      await inside("[data-event-list-engine]");
      // 残っている件数は、最後に取得したものだと断る。
      await inside("[data-event-list-last]");
    } else await inside("[data-event-list-brief]");
    expect(await smallestFont(list)).toBeGreaterThanOrEqual(10);
  });

test("a frame too small for the list says so while editing", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  const project = withList();
  Object.assign(
    project.screens
      .find((screen: { id: string }) => screen.id === START)
      .objects.at(-1),
    { width: 120, height: 20 },
  );
  await openSample(page, project);
  await expect(mainCanvas(page).locator("[data-event-list-brief]")).toHaveText(
    "枠が小さすぎます",
  );
  await expect(
    mainCanvas(page).locator("[data-event-list-brief]"),
  ).toBeVisible();
});

test("the list in a preview window scrolls with the wheel", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList({ ack: true }));
  await preview(page);
  await setSnapshot(page, snapshot(2, 28));
  await page
    .getByRole("button", { name: "画面を小窓で表示確認", exact: true })
    .click();
  const dialog = page.getByRole("dialog", { name: "画面を小窓で表示確認" });
  await dialog.locator(`input[value="${START}"]`).check();
  await dialog.getByRole("button", { name: "小窓を表示", exact: true }).click();
  const scroller = page
    .locator("[data-screen-painting] [data-event-list]")
    .getByRole("group", { name: "現在の警報" });
  await expect(scroller.getByRole("checkbox")).toHaveCount(0);
  await scroller.hover();
  await page.mouse.wheel(0, 200);
  await expect
    .poll(() => scroller.evaluate((node) => node.scrollTop))
    .toBeGreaterThan(50);
});

test("the list in an embedded screen scrolls with the wheel", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  // 一覧のある画面を、別の画面に埋め込む。
  const project = withList({ ack: true });
  const screen = structuredClone(project.screens[0]);
  project.screens.push({
    ...screen,
    id: "0199f6aa-0000-7000-8000-00000000e100",
    name: "埋め込み元",
    objects: [project.screens[0].objects.pop()],
  });
  delete project.screens.at(-1).layers;
  project.screens[0].objects.push({
    id: "0199f6aa-0000-7000-8000-00000000e101",
    order: 991,
    x: 0,
    y: 0,
    width: project.screens[0].width,
    height: project.screens[0].height,
    rotation: 0,
    shape: {
      type: "screenView",
      screenId: "0199f6aa-0000-7000-8000-00000000e100",
      fit: "contain",
    },
  });
  await openSample(page, project);
  await preview(page);
  await setSnapshot(page, snapshot(2, 28));
  const list = mainCanvas(page).locator("[data-screen-view] [data-event-list]");
  const scroller = list.getByRole("group", { name: "現在の警報" });
  await scroller.hover();
  await page.mouse.wheel(0, 200);
  await expect
    .poll(() => scroller.evaluate((node) => node.scrollTop))
    .toBeGreaterThan(50);
  // 埋め込みの中からは画面を移らない。
  await expect(list.getByRole("button")).toHaveCount(0);
});

const ackRequests = (page: Page) =>
  page.evaluate(() => (window as any).__bantoAlarmMock.ackRequests());
const pick = (list: Locator, name: string) =>
  list.getByRole("checkbox", { name: `${name} を選ぶ`, exact: true });

test("only the chosen alarms are acknowledged, as in the alarm list", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  await openSample(page, withList({ ack: true }));
  await preview(page);
  await setSnapshot(page, snapshot(4, 1));
  const list = mainCanvas(page).locator("[data-event-list]");
  const send = list.locator("[data-event-list-ack]");
  await expect(send).toHaveText("選んだ警報を ACK");
  await expect(send).toBeDisabled();
  // 確認済みの警報は選べない。「すべて ACK」は窓だけ。
  await expect(pick(list, "警報 5")).toBeDisabled();
  await expect(list.getByRole("button", { name: "すべて ACK" })).toHaveCount(0);

  await pick(list, "警報 4").check();
  await pick(list, "警報 3").check();
  await expect(send).toHaveText("選んだ 2 件を ACK");
  // 選んだ後に再発生した警報は、選択から外れる。
  const again = snapshot(4, 1);
  again.engine.conditions["alarm-3"].recurrence = 1;
  await setSnapshot(page, again);
  await expect(pick(list, "警報 3")).not.toBeChecked();
  await expect(send).toHaveText("選んだ 1 件を ACK");
  await send.click();
  await expect
    .poll(() => ackRequests(page))
    .toEqual([
      [{ conditionId: "alarm-4", occurrence: "occ-4", recurrence: 0 }],
    ]);
  await expect(list.locator('[data-alarm-row="alarm-4"]')).toHaveAttribute(
    "data-alarm-state",
    "activeAcked",
  );
  const results = list.locator("[data-event-list-results]");
  await expect(results).toContainText("警報 4: 受理");
  await expect(send).toBeDisabled();

  // 窓も同じ状態になる。
  await list.getByRole("button", { name: "一覧を開く" }).click();
  const dialog = page.getByRole("dialog", { name: "アラーム一覧" });
  await expect(dialog.locator('[data-alarm-row="alarm-4"]')).toHaveAttribute(
    "data-alarm-state",
    "activeAcked",
  );
  await page.keyboard.press("Escape");
  await results.getByRole("button", { name: "閉じる" }).click();
  await expect(results).toHaveCount(0);

  // 断られたら、理由を出す。
  await page.evaluate(() =>
    (window as any).__bantoAlarmMock.refuseAck("unauthorized"),
  );
  await pick(list, "警報 2").check();
  await send.click();
  await expect(results.getByRole("alert")).toContainText(/ACK/);
});

test("a change of the applied Project drops the choice and the answer on the way", async ({
  page,
}) => {
  await mockAlarmEntry(
    page,
    `const ack = feed.ack;
     feed.ack = async (items) => {
       if (window.__holdAck) await new Promise((done) => (window.__releaseAck = done));
       return ack(items);
     };`,
  );
  await openSample(page, withList({ ack: true }));
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  const send = list.locator("[data-event-list-ack]");
  await setSnapshot(page, snapshot(3, 0));
  await pick(list, "警報 1").check();
  await page.evaluate(() => ((window as any).__holdAck = true));
  await send.click();
  await expect
    .poll(() => page.evaluate(() => !!(window as any).__releaseAck))
    .toBe(true);
  // 待っている間は、もう一度送れない。
  await expect(send).toBeDisabled();
  const other = snapshot(3, 0);
  other.engine.session = { id: "session-2", generation: 2 };
  await setSnapshot(page, other);
  await expect(pick(list, "警報 1")).not.toBeChecked();
  await page.evaluate(() => (window as any).__releaseAck());
  await expect.poll(() => ackRequests(page)).toHaveLength(1);
  await expect(pick(list, "警報 2")).toBeEnabled();
  await expect(list.locator("[data-event-list-results]")).toHaveCount(0);

  await pick(list, "警報 2").check();
  const next = snapshot(3, 0);
  next.applied.projectRevision += 1;
  next.engine.session = { id: "session-2", generation: 2 };
  await setSnapshot(page, next);
  await expect(pick(list, "警報 2")).not.toBeChecked();
  await expect(send).toBeDisabled();
});

test("a server that needs a login is acknowledged in the alarm list", async ({
  page,
}) => {
  await mockAlarmEntry(
    page,
    `window.__watched = 0;
     feed.alarmSession = {
       current: async () => null,
       subscribe: async () => () => {},
       watch: async () => { window.__watched++; return () => {}; },
       login: async () => { throw new Error("unused"); },
       logout: async () => {},
     };`,
  );
  await openSample(page, withList({ ack: true }));
  await preview(page);
  await setSnapshot(page, snapshot(2, 0));
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-row]")).toHaveCount(2);
  await expect(list.locator("[data-event-list-ack-reason]")).toContainText(
    "ACK は「一覧を開く」から",
  );
  await expect(list.getByRole("checkbox")).toHaveCount(0);
  // 部品はログインを見せる窓として数えない。
  expect(await page.evaluate(() => (window as any).__watched)).toBe(0);
});

test("a small frame keeps the table and floats the ACK results", async ({
  page,
}) => {
  await mockAlarmEntry(page);
  const project = withList({ ack: true });
  Object.assign(
    project.screens
      .find((screen: { id: string }) => screen.id === START)
      .objects.at(-1),
    { width: 520, height: 130 },
  );
  await openSample(page, project);
  await preview(page);
  await setSnapshot(page, snapshot(4, 0));
  const list = mainCanvas(page).locator("[data-event-list]");
  await pick(list, "警報 4").check();
  await list.locator("[data-event-list-ack]").click();
  const results = list.locator("[data-event-list-results]");
  await expect(results).toContainText("警報 4: 受理");
  await expect(list.locator("[data-alarm-row]").first()).toBeVisible();
  // 重ねた結果に隠れる未確認も、枠の外に数える。
  const outside = list.locator("[data-event-list-outside]");
  await expect(outside).toHaveText("枠の外に未確認 3 件");
  await results.getByRole("button", { name: "閉じる" }).click();
  await expect(results).toHaveCount(0);
});

const HOLD_ACK = `
  const ack = feed.ack;
  feed.ack = async (items) => {
    if (window.__holdAck) await new Promise((done, fail) => {
      window.__releaseAck = done;
      window.__refuseAck = () => fail(new Error("unauthorized"));
    });
    return ack(items);
  };`;

for (const answer of ["accepted", "refused"] as const)
  test(`an answer sent before the state went away and came back is not shown: ${answer}`, async ({
    page,
  }) => {
    await mockAlarmEntry(page, HOLD_ACK);
    await openSample(page, withList({ ack: true }));
    await preview(page);
    const list = mainCanvas(page).locator("[data-event-list]");
    const show = async (session: string) => {
      const value = snapshot(3, 0);
      value.engine.session = { id: session, generation: 1 };
      await setSnapshot(page, value);
    };
    await show("a");
    await pick(list, "警報 1").check();
    await page.evaluate(() => ((window as any).__holdAck = true));
    await list.locator("[data-event-list-ack]").click();
    await expect
      .poll(() => page.evaluate(() => !!(window as any).__releaseAck))
      .toBe(true);
    // 待つ間に A → B → A と戻る。
    await show("b");
    await expect(pick(list, "警報 1")).not.toBeChecked();
    await show("a");
    await page.evaluate((answer) => {
      const w = window as any;
      if (answer === "accepted") w.__releaseAck();
      else w.__refuseAck();
    }, answer);
    await expect(pick(list, "警報 2")).toBeEnabled();
    await expect(list.locator("[data-event-list-results]")).toHaveCount(0);
  });

for (const place of ["part", "window"] as const)
  test(`rows of the previous feed are not acknowledged through the next one: ${place}`, async ({
    page,
  }) => {
    await mockAlarmEntry(
      page,
      `const { writable, fromStore } = await import("/@id/svelte/store");
       const next = createMockAlarmFeed();
       const read = next.feed.snapshot;
       next.feed.snapshot = async () => {
         await new Promise((done) => (window.__releaseRead = done));
         return read();
       };
       const store = writable(feed);
       const state = fromStore(store);
       window.__alarmFeed = () => state.current;
       window.__next = next.control;
       window.__switch = () => store.set(next.feed);`,
    );
    await openSample(page, withList({ ack: true }));
    await preview(page);
    await setSnapshot(page, snapshot(3, 0));
    const part = mainCanvas(page).locator("[data-event-list]");
    let list: Locator = part;
    if (place === "window") {
      await part.getByRole("button", { name: "一覧を開く" }).click();
      list = page.getByRole("dialog", { name: "アラーム一覧" });
    }
    const send = list.getByRole("button", { name: /^選んだ.*を ACK$/ });
    await pick(list, "警報 1").check();
    await expect(send).toBeEnabled();
    await page.evaluate(
      (value) => {
        const w = window as any;
        w.__next.setSnapshot(value);
        w.__switch();
      },
      snapshot(3, 0),
    );
    await expect
      .poll(() => page.evaluate(() => !!(window as any).__releaseRead))
      .toBe(true);
    // 前の feed の行は残っていても、選べず、送れない。
    await expect(list.locator("[data-alarm-row]")).toHaveCount(3);
    await expect(pick(list, "警報 1")).not.toBeChecked();
    await expect(pick(list, "警報 1")).toBeDisabled();
    await expect(send).toBeDisabled();
    // 新しい feed の写しが届いたら、選び直して送る。
    await expect(async () => {
      await page.evaluate(() => (window as any).__releaseRead());
      await expect(pick(list, "警報 1")).toBeEnabled({ timeout: 200 });
    }).toPass();
    await expect(pick(list, "警報 1")).not.toBeChecked();
    await pick(list, "警報 1").check();
    await send.click();
    await expect
      .poll(() =>
        page.evaluate(() => (window as any).__next.ackRequests().length),
      )
      .toBe(1);
    expect(await ackRequests(page)).toEqual([]);
  });
