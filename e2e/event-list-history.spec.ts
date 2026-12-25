import { test, expect, type Locator, type Page } from "@playwright/test";
import { mainCanvas } from "./helpers/designer";
import {
  mockAlarmEntry,
  openSample,
  preview,
  setSnapshot,
  snapshot,
  START,
  withList,
} from "./helpers/event-list";

// 画面に置く警報の履歴。仕様: docs/design/graphics/event-list-part.md の「更新」
test.use({ timezoneId: "Asia/Tokyo" });

const HISTORY = {
  source: "alarmHistory",
  title: undefined,
  columns: ["time", "kind", "name", "message"],
};
/** `from`〜`to` の番号の出来事。 */
const events = (from: number, to: number, session = "s") =>
  Array.from({ length: to - from + 1 }, (_, index) => {
    const seq = from + index;
    return {
      seq,
      sessionId: session,
      event: {
        atMs: Date.UTC(2026, 10, 17, 0, 0, seq),
        conditionId: "alarm-1",
        kind: seq % 2 ? "occurred" : "returned",
        detail: {},
      },
      display: {
        name: `警報 ${seq}`,
        message: "メッセージ",
        severity: "high",
        limitLabel: null,
      },
    };
  });
const setHistory = (page: Page, value: unknown) =>
  page.evaluate(
    (value) => (window as any).__bantoAlarmMock.setHistory(value),
    value,
  );
/** 警報の変化の知らせ（現在の行は変わらない）。 */
const tell = (page: Page) =>
  page.evaluate(() =>
    (window as any).__bantoAlarmMock.emit({
      session: { id: "session-1", generation: 1 },
      seq: 0,
      conditions: {},
      engineUnavailable: null,
    }),
  );
const queries = (page: Page) =>
  page.evaluate(() => (window as any).__bantoAlarmMock.historyQueries().length);
const seqs = (list: Locator) =>
  list
    .locator("[data-alarm-event]")
    .evaluateAll((rows) =>
      rows.map((row) => Number((row as HTMLElement).dataset.alarmEvent)),
    );

/** 時計を試験が進める。読み直しは 5 秒・30 秒の間隔。 */
async function open(
  page: Page,
  project: unknown,
  { setup = "", history = events(1, 3) } = {},
) {
  await page.clock.install();
  await mockAlarmEntry(page, setup);
  await openSample(page, project);
  await setSnapshot(page, snapshot(1, 0));
  await setHistory(page, history);
}

test("the source is switched to the history in the Inspector", async ({
  page,
}) => {
  await open(page, withList({ ack: true }));
  await mainCanvas(page).locator("[data-event-list]").click({ force: true });
  const source = page.getByLabel("出すもの", { exact: true });
  await expect(source).toHaveValue("alarmCurrent");
  await source.selectOption({ label: "警報の履歴" });
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list).toHaveAttribute("data-event-list", "alarmHistory");
  await expect(list.getByRole("columnheader")).toHaveText([
    "時刻",
    "種類",
    "名前",
    "メッセージ",
    "備考",
  ]);
  // 編集中は見本だけで、履歴を読まない。
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  await expect(list).not.toContainText("警報 3");
  expect(await queries(page)).toBe(0);
  await expect(
    page.getByRole("checkbox", { name: "選んだ警報を ACK できるようにする" }),
  ).toHaveCount(0);
  const columns = page.getByRole("group", { name: "表の列", exact: true });
  await expect(
    columns.getByRole("button", { name: "「時刻」の列を外す" }),
  ).toBeDisabled();
  await columns.getByLabel("足す列").selectOption({ label: "値" });
  await expect(list.getByRole("columnheader").last()).toHaveText("値");
});

test("two lists share one read, and open the history of the alarm list", async ({
  page,
}) => {
  const project = withList(HISTORY);
  const objects = project.screens.find(
    (screen: { id: string }) => screen.id === START,
  ).objects;
  objects.push({
    ...structuredClone(objects.at(-1)),
    id: "0199f6aa-0000-7000-8000-00000000e002",
    order: 991,
    y: 260,
  });
  await open(page, project);
  await preview(page);
  const lists = mainCanvas(page).locator("[data-event-list]");
  await expect(lists).toHaveCount(2);
  for (const list of await lists.all()) {
    await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
    expect(await seqs(list)).toEqual([3, 2, 1]);
  }
  const first = lists.first();
  await expect(first.locator("[data-event-list-title]")).toHaveText(
    "警報の履歴",
  );
  await expect(first.locator("[data-event-list-count]")).toHaveText(
    "最新 3 件",
  );
  await expect(first.locator("[data-alarm-event]").first()).toHaveText(
    /11\/17 09:00:03\s*発生\s*警報 3\s*メッセージ/,
  );
  expect(await queries(page)).toBe(1);

  await first.getByRole("button", { name: "一覧を開く" }).click();
  const dialog = page.getByRole("dialog", { name: "アラーム一覧" });
  await expect(dialog.getByRole("tab", { name: "履歴" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(dialog.locator("[data-alarm-event]")).toHaveCount(3);
  expect(await seqs(dialog)).toEqual([3, 2, 1]);
});

test("the history follows the events, and also without being told", async ({
  page,
}) => {
  await open(page, withList(HISTORY));
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  // 続けて来た知らせは 1 回の読み直しにまとめる。
  await setHistory(page, events(1, 5));
  for (let n = 0; n < 5; n += 1) await tell(page);
  await page.clock.runFor(5_000);
  await expect(list.locator("[data-alarm-event]")).toHaveCount(5);
  expect(await queries(page)).toBeLessThanOrEqual(3);
  // 切断の間に始まって終わった警報など、知らせの無い出来事。
  await setHistory(page, events(1, 6));
  await page.clock.runFor(30_000);
  await expect(list.locator("[data-alarm-event]")).toHaveCount(6);

  // 画面を離れたら読まない。
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const before = await queries(page);
  await page.clock.runFor(90_000);
  expect(await queries(page)).toBe(before);
});

test("the table stays still while looking below, and tells the new events", async ({
  page,
}) => {
  await open(page, withList(HISTORY), { history: events(1, 60) });
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(60);
  const scroller = list.getByRole("group");
  await scroller.evaluate((node) => (node.scrollTop = 200));
  const top = await scroller.evaluate((node) => node.scrollTop);
  expect(top).toBeGreaterThan(0);
  const fresh = list.locator("[data-event-list-new]");
  const reread = async (history: unknown) => {
    await setHistory(page, history);
    await tell(page);
    await page.clock.runFor(5_000);
  };
  await reread(events(1, 62));
  await expect(fresh).toHaveText("新しい出来事 2 件");
  expect((await seqs(list))[0]).toBe(60);
  expect(await scroller.evaluate((node) => node.scrollTop)).toBe(top);
  // 100 件を超えたら、間に表示していない行があると言う。
  await reread(events(1, 300));
  await expect(fresh).toContainText("100 件以上");
  await expect(fresh).toContainText("表示していない行があります");
  // 履歴が作り直されたら、件数を言わない。
  await reread(events(1, 5, "other"));
  await expect(fresh).toHaveText(
    "新しい出来事があります（件数は分かりません）",
  );
  expect((await seqs(list))[0]).toBe(60);
  await reread(events(1, 300));
  await fresh.click();
  await expect(fresh).toHaveCount(0);
  await expect(list.locator("[data-alarm-event]")).toHaveCount(100);
  expect((await seqs(list))[0]).toBe(300);
  expect(await scroller.evaluate((node) => node.scrollTop)).toBe(0);

  // 先頭まで戻しても、新しい行になる。
  await scroller.evaluate((node) => (node.scrollTop = 200));
  await reread(events(1, 301));
  await expect(fresh).toHaveText("新しい出来事 1 件");
  await scroller.evaluate((node) => (node.scrollTop = 0));
  await expect(fresh).toHaveCount(0);
  await expect.poll(async () => (await seqs(list))[0]).toBe(301);
});

test("a history that cannot be read says when it stopped", async ({ page }) => {
  await open(page, withList(HISTORY), {
    setup: `const read = feed.history;
      feed.history = async (query) => {
        if (window.__history === "refuse") throw new Error("queryFailed");
        if (window.__history === "silent") return new Promise(() => {});
        return read(query);
      };`,
  });
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  const notice = list.locator("[data-event-list-notice]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  await expect(notice).toHaveCount(0);
  const mode = (value: string | null) =>
    page.evaluate((value) => ((window as any).__history = value), value);
  await mode("refuse");
  await page.clock.runFor(30_000);
  await expect(notice).toHaveText(
    /^更新が止まっています（最終 \d+\/\d+ \d\d:\d\d:\d\d）.*取得できません/,
  );
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  await mode(null);
  await page.clock.runFor(30_000);
  await expect(notice).toHaveCount(0);
  // 応答が来ないときも、待ち続けずに知らせ、次へ進む。
  await mode("silent");
  await page.clock.runFor(60_000);
  await expect(notice).toContainText("履歴の応答がありません");
  await mode(null);
  await page.clock.runFor(60_000);
  await expect(notice).toHaveCount(0);
});

test("rows and late answers of the previous feed are not shown", async ({
  page,
}) => {
  await open(page, withList(HISTORY), {
    setup: `const { writable, fromStore } = await import("/@id/svelte/store");
      const next = createMockAlarmFeed();
      const store = writable(feed);
      const state = fromStore(store);
      window.__alarmFeed = () => state.current;
      window.__next = next.control;
      window.__switch = (to) => store.set(to === "next" ? next.feed : feed);`,
  });
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  // A の応答を止めたまま B へ替え、A へ戻す。
  await page.evaluate(() => (window as any).__bantoAlarmMock.holdHistory());
  await tell(page);
  await page.clock.runFor(5_000);
  await page.evaluate(
    ([value, history]) => {
      const w = window as any;
      w.__next.setSnapshot(value);
      w.__next.setHistory(history);
      w.__switch("next");
    },
    [snapshot(1, 0), events(11, 12)] as const,
  );
  await expect.poll(() => seqs(list)).toEqual([12, 11]);
  await setHistory(page, events(21, 21));
  await page.evaluate(() => (window as any).__switch("first"));
  await expect.poll(() => seqs(list)).toEqual([]);
  await expect(list).toContainText("読み込んでいます");
  await page.evaluate(() => (window as any).__bantoAlarmMock.releaseHistory());
  await expect.poll(() => seqs(list)).toEqual([21]);
});

test("the reasons for not monitoring stay above the history", async ({
  page,
}) => {
  await open(page, withList(HISTORY));
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await setSnapshot(
    page,
    snapshot(1, 0, { engineUnavailable: "disconnected" }),
  );
  await expect(list.locator("[data-event-list-engine]")).toBeVisible();
  await expect(list.locator("[data-alarm-event]")).toHaveCount(3);
  await setSnapshot(page, {
    ...snapshot(1, 0),
    historyWriteFailure: { unrecordedEvents: 2, reason: "diskFull" },
  });
  await expect(list.locator("[data-event-list-notice]")).toBeVisible();
});

test("the operator view shows the history in its language", async ({
  page,
}) => {
  const project = withList(HISTORY);
  await open(page, project);
  await preview(page);
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語").selectOption("en");
  const list = page.locator('[data-operator-region="main"] [data-event-list]');
  await expect(list.locator("[data-event-list-title]")).toHaveText(
    "Alarm history",
  );
  await expect(list.locator("[data-event-list-count]")).toHaveText("Latest 3");
  await expect(list.getByRole("columnheader").first()).toHaveText("Time");
  const name = list
    .locator("[data-alarm-event] td")
    .filter({ hasText: /^警報 3$/ });
  await expect(name).toHaveAttribute("lang", "ja");
});

for (const [name, size] of [
  ["narrow", { width: 90, height: 200 }],
  ["short", { width: 640, height: 40 }],
  ["tiny", { width: 60, height: 16 }],
] as const)
  test(`a small frame keeps its text inside: ${name}`, async ({ page }) => {
    const project = withList(HISTORY);
    Object.assign(
      project.screens
        .find((screen: { id: string }) => screen.id === START)
        .objects.at(-1),
      size,
    );
    await open(page, project);
    await preview(page);
    const list = mainCanvas(page).locator("[data-event-list]");
    await expect(list).toHaveAttribute("data-cramped", "");
    const clipped = await list.evaluate((root) => {
      const frame = root.getBoundingClientRect();
      return [...root.querySelectorAll("p, header")]
        .map((node) => node.getBoundingClientRect())
        .some(
          (box) =>
            box.width > 0 &&
            (box.right > frame.right + 1 || box.bottom > frame.bottom + 1),
        );
    });
    expect(clipped).toBe(false);
  });

test("rows held while scrolled do not come back after the permission was lost", async ({
  page,
}) => {
  await open(page, withList(HISTORY), {
    history: events(1, 60),
    setup: `const read = feed.history;
      feed.history = async (query) => {
        if (window.__denied) throw new Error("forbidden");
        return read(query);
      };`,
  });
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(60);
  const scroller = list.getByRole("group");
  await scroller.evaluate((node) => (node.scrollTop = 200));
  await setHistory(page, events(1, 61));
  await page.clock.runFor(30_000);
  await expect(list.locator("[data-event-list-new]")).toHaveText(
    "新しい出来事 1 件",
  );
  await page.evaluate(() => ((window as any).__denied = true));
  await page.clock.runFor(30_000);
  await expect(list.locator("[data-alarm-event]")).toHaveCount(0);
  await expect(list.locator("[data-event-list-notice]")).toContainText(
    "取得できません",
  );
  await page.evaluate(() => ((window as any).__denied = false));
  await page.clock.runFor(30_000);
  await expect.poll(async () => (await seqs(list))[0]).toBe(61);
  await expect(list.locator("[data-event-list-new]")).toHaveCount(0);
});

test("another account does not see the held rows or a late answer", async ({
  page,
}) => {
  await open(page, withList(HISTORY), {
    history: events(1, 60),
    setup: `const { writable, fromStore } = await import("/@id/svelte/store");
      const viewer = writable("a");
      const viewing = fromStore(viewer);
      window.__viewer = () => viewing.current;
      window.__login = (name) => viewer.set(name);`,
  });
  await preview(page);
  const list = mainCanvas(page).locator("[data-event-list]");
  await expect(list.locator("[data-alarm-event]")).toHaveCount(60);
  await list.getByRole("group").evaluate((node) => (node.scrollTop = 200));
  await page.evaluate(() => (window as any).__bantoAlarmMock.holdHistory());
  await page.clock.runFor(30_000);
  await page.evaluate(() => (window as any).__login("b"));
  await expect(list.locator("[data-alarm-event]")).toHaveCount(0);
  await setHistory(page, events(70, 71));
  await page.evaluate(() => (window as any).__bantoAlarmMock.releaseHistory());
  await expect.poll(() => seqs(list)).toEqual([71, 70]);
});

test("the alarm list window left open drops what the previous account chose and read", async ({
  page,
}) => {
  await open(page, withList(HISTORY), {
    setup: `const { writable, fromStore } = await import("/@id/svelte/store");
      const viewer = writable("a");
      const viewing = fromStore(viewer);
      window.__viewer = () => viewing.current;
      window.__login = (name) => viewer.set(name);
      const ack = feed.ack;
      feed.ack = async (items) => {
        await new Promise((done) => (window.__releaseAck = done));
        return ack(items);
      };`,
  });
  await preview(page);
  await setSnapshot(page, snapshot(2, 0));
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "アラーム一覧" });
  const pick = (name: string) =>
    dialog.getByRole("checkbox", { name: `${name} を選ぶ`, exact: true });
  const login = (name: string) =>
    page.evaluate((name) => (window as any).__login(name), name);
  await pick("警報 1").check();
  await dialog.getByRole("button", { name: /^選んだ.*を ACK$/ }).click();
  await expect
    .poll(() => page.evaluate(() => !!(window as any).__releaseAck))
    .toBe(true);
  await login("b");
  await expect(pick("警報 1")).not.toBeChecked();
  await page.evaluate(() => (window as any).__releaseAck());
  await expect(dialog.locator('[data-alarm-row="alarm-1"]')).toHaveAttribute(
    "data-alarm-state",
    "activeAcked",
  );
  await expect(dialog).not.toContainText("受理");

  // 履歴も、前の人の行と遅れた応答を出さない。
  await dialog.getByRole("tab", { name: "履歴" }).click();
  await expect.poll(() => seqs(dialog)).toEqual([3, 2, 1]);
  await page.evaluate(() => (window as any).__bantoAlarmMock.holdHistory());
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await login("c");
  await expect.poll(() => seqs(dialog)).toEqual([]);
  await setHistory(page, events(8, 9));
  await page.evaluate(() => (window as any).__bantoAlarmMock.releaseHistory());
  await expect.poll(() => seqs(dialog)).toEqual([9, 8]);
});

test("the operation history is chosen in the Inspector, and the preview says where it shows", async ({
  page,
}) => {
  await open(page, withList({ ack: true, title: undefined }));
  const list = mainCanvas(page).locator("[data-event-list]");
  await list.click({ force: true });
  await page
    .getByLabel("出すもの", { exact: true })
    .selectOption({ label: "操作履歴" });
  await expect(list).toHaveAttribute("data-event-list", "operationHistory");
  await expect(list.locator("[data-event-list-title]")).toHaveText("操作履歴");
  await expect(list.getByRole("columnheader")).toHaveText([
    "受付時刻",
    "利用者",
    "機器",
    "操作",
    "書こうとした値",
    "区分",
    "理由",
  ]);
  await expect(list.locator("tbody tr")).toHaveCount(3);
  const columns = page.getByRole("group", { name: "表の列", exact: true });
  for (const name of ["受付時刻", "機器", "操作", "区分"])
    await expect(
      columns.getByRole("button", { name: `「${name}」の列を外す` }),
    ).toBeDisabled();

  // Editor は操作の記録を読めない。空の表を「履歴なし」と見せない。
  await preview(page);
  await expect(list.locator("[data-event-list-notice]")).toHaveText(
    "操作履歴は Runtime で表示します",
  );
  await expect(list.locator("tbody tr")).toHaveCount(0);
  await expect(list).not.toContainText("該当する履歴はありません");
  await expect(list.getByRole("button", { name: "一覧を開く" })).toHaveCount(0);
});
