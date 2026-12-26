import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { japaneseIn } from "./helpers/japanese";
import { openProject } from "./helpers/project-files";

// scada-server の警報の写しを一覧に出す（#480 P6b-2b、警報サーバー接続の設計 §5.1）。
// 端末の host の代わりに、テスト用のエントリーで `server_alarm_*` の invoke と event を
// 偽物にし、製品の `serverAlarmFeed` を App の `alarmFeed` に渡す。
test.use({ timezoneId: "Asia/Tokyo" });

/** 「表示中の n 件を ACK」。 */
const ACK_SHOWN = /^表示中の \d+ 件を ACK$/;
const PROJECT = sample.manifest.projectId;
const TEMP = sample.alarms.definitions[0].id;
const PUMP = sample.alarms.definitions[1].id;
const START = sample.operatorFrame.startScreenId;
const ALARM_BUTTON = "0199f6ab-0000-7000-8000-000000000991";

async function serverFeedEntry(
  page: Page,
  allowScadaAck = true,
  ackGeneration?: number,
) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);/;
    expect(original).toMatch(mount);
    const injected = `
      const { serverAlarmFeed } = await import("/src/lib/server-alarm-feed.ts");
      const { writable, fromStore } = await import("/@id/svelte/store");
      const viewer = writable("a");
      const viewing = fromStore(viewer);
      window.__login = (name) => viewer.set(name);
      const handlers = new Map();
      const state = {
        snapshot: { source: "alarmServer", status: null, connected: false, current: false,
                    awaiting: "connecting", error: null,
                    mirror: null, buzzer: "quiet", buzzerSound: null },
        history: [],
        historyId: "h",
        queries: [],
        session: null,
        logins: [],
        acks: [],
        ackGenerations: [], silences: 0,
        ackError: null,
        // host のログインの番号と、server の今の警報サーバーの接続（#548 オーナー）。
        generation: 0,
        connection: "c",
        viewers: new Set(),
        nextViewer: 0,
        logouts: 0,
      };
      const fire = (name, payload) => {
        for (const handler of handlers.get(name) ?? []) handler({ payload });
      };
      const invoke = async (command, args) => {
        if (command === "server_alarm_snapshot") return state.snapshot;
        if (command === "server_alarm_history") {
          state.queries.push(args.query);
          const before = args.query.before;
          const events = state.history.filter((row) =>
            (before == null || row.seq < before) &&
            (!args.query.kind || args.query.kind.split(",").includes(row.kind)) &&
            [...new Set([...Object.keys(args.query.labels ?? {}), ...(args.query.label_missing ?? [])])]
              .every((key) => row.labels?.[key] === undefined
                ? (args.query.label_missing ?? []).includes(key)
                : (args.query.labels?.[key] ?? []).includes(row.labels[key])));
          const page = { connectionId: state.connection, historyId: state.historyId,
                   events: events.slice(0, 100), nextBefore: null };
          if (state.failHistory) {
            state.failHistory = false;
            throw { code: "alarm_server_unreachable", message: "x" };
          }
          if (state.holdHistory && (before == null || state.holdHistory === "any")) {
            state.holdHistory = false;
            await new Promise(resolve => { state.releaseHistory = resolve; });
          }
          return page;
        }
        if (command === "server_alarm_buzzer_silence") {state.silences++; return "silenced";}
        // 警報サーバーのログインと ACK（#480 P6b-3）。トークンは host の外へ出ない。
        if (command === "server_alarm_session") {
          const read = state.session;
          if (state.holdNextRead) {
            // この読み出しの応答を、試験が放すまで止める。
            state.holdNextRead = false;
            return new Promise((resolve) => { state.releaseRead = () => resolve(read); });
          }
          if (state.logoutWhileNextRead) {
            // host が読んだ後、応答が届く前に別の窓のログアウトが知らされた。
            state.logoutWhileNextRead = false;
            state.session = null;
            fire("server_alarm_session", null);
          }
          return read;
        }
        if (command === "server_alarm_login") {
          // host と server は小窓を開いたときの接続でなければ何も送らない（#548 Codex）。
          if (args.connectionId !== state.connection)
            throw { code: "alarm_connection_changed", message: "x" };
          state.logins.push({ username: args.username, need: args.need });
          if (state.holdNextLogin) {
            // このログインの応答を、試験が放すまで止める。
            state.holdNextLogin = false;
            await new Promise((resolve) => { state.releaseLogin = resolve; });
          }
          if (args.need !== "viewer" && args.password !== "pw") throw { code: "alarm_login_failed", message: "x" };
          const answer = { username: args.username, viewer: args.need === "viewer", canAck: true, canDefine: false,
                           connectionId: state.connection, generation: ++state.generation };
          if (state.logoutBeforeAnswer) {
            // 応答を待つ間に別の窓がログアウトした（その知らせは先に届いた）。
            state.logoutBeforeAnswer = false;
            state.session = null;
            fire("server_alarm_session", null);
            return answer;
          }
          state.session = answer;
          fire("server_alarm_session", state.session);
          return state.session;
        }
        // 見せている窓を数え、最後の窓が閉じたらログアウトする（§6.1 Q3）。
        if (command === "server_alarm_session_watch") {
          state.viewers.add(++state.nextViewer);
          return state.nextViewer;
        }
        if (command === "server_alarm_session_unwatch") {
          if (state.viewers.delete(args.handle) && state.viewers.size === 0 && state.session) {
            state.session = null;
            state.logouts += 1;
            fire("server_alarm_session", null);
          }
          return null;
        }
        if (command === "server_alarm_logout") {
          state.session = null;
          fire("server_alarm_session", null);
          if (state.loginElsewhereDuringLogout) {
            // ログアウトの応答を待つ間に、別の窓で B がログインした。
            state.loginElsewhereDuringLogout = false;
            state.session = { username: "boss", canAck: true, canDefine: false,
                              connectionId: state.connection, generation: ++state.generation };
            fire("server_alarm_session", state.session);
          }
          return null;
        }
        if (command === "server_alarm_ack") {
          state.acks.push(args.request);
          state.ackGenerations.push(args.desktopActor ?? args.generation);
          if(args.desktopActor){
             if(args.request.connectionId!==state.connection) throw {code:"alarm_connection_changed"};
             return {connectionId:"c",results:args.request.items.map(item=>({...item,result:"accepted"}))};
          }
          if (!state.session) throw { code: "alarm_session_expired", message: "x" };
          // host と同じ照合: 画面が見ていたログインと、server の今の接続。
          if (args.generation !== state.session.generation)
            throw { code: "alarm_session_changed", message: "x" };
          if (args.request.connectionId !== state.connection)
            throw { code: "alarm_connection_changed", message: "x" };
          if (state.ackError) {
            state.session = null;
            fire("server_alarm_session", null);
            throw { code: state.ackError, message: "x" };
          }
          const answer = { connectionId: "c", results: args.request.items.map(
            (item) => ({ ...item, result: state.ackResult ?? "accepted" })) };
          if (state.holdNextAck) {
            // この ACK の応答を、試験が放すまで止める。
            state.holdNextAck = false;
            return new Promise((resolve) => { state.releaseAck = () => resolve(answer); });
          }
          return answer;
        }
        throw new Error("unexpected " + command);
      };
      const listen = async (name, handler) => {
        const set = handlers.get(name) ?? new Set();
        set.add(handler);
        handlers.set(name, set);
        return () => set.delete(handler);
      };
      window.__serverAlarm = {
        setSnapshot(snapshot) { state.snapshot = snapshot; fire("server_alarm_lagged", null); },
        emit(change) { fire("server_alarm_changed", change); },
        setHistory(rows, historyId) { state.history = rows; if (historyId) state.historyId = historyId; },
        holdHistory(any) { state.holdHistory = any ? "any" : true; },
        failNextHistory() { state.failHistory = true; },
        releaseHistory() { state.releaseHistory(); },
        queries: () => state.queries,
        logins: () => state.logins,
        acks: () => state.acks,
        expireNextAck(code) { state.ackError = code; },
        ackGenerations: () => state.ackGenerations, silences: () => state.silences,
        // 別の窓で別の人がログインした（画面への知らせはまだ届いていない）。
        switchUserQuietly(username) {
          state.session = { ...state.session, username, generation: ++state.generation };
        },
        setConnection(id) { state.connection = id; },
        logoutBeforeNextAnswer() { state.logoutBeforeAnswer = true; },
        logoutWhileNextRead() { state.logoutWhileNextRead = true; },
        holdNextRead() { state.holdNextRead = true; state.releaseRead = null; },
        readHeld: () => !!state.releaseRead,
        holdNextAck(result) { state.holdNextAck = true; state.ackResult = result; },
        holdNextLogin() { state.holdNextLogin = true; },
        releaseLogin() { state.releaseLogin(); },
        releaseAck() { state.releaseAck?.(); },
        releaseRead() { state.releaseRead?.(); },
        loginElsewhereDuringLogout() { state.loginElsewhereDuringLogout = true; },
        holdOtherAlarmWindow() { state.viewers.add(-1); },
        viewers: () => state.viewers.size,
        logouts: () => state.logouts,
      };
      mount(App, {target: document.getElementById("app"), props: {get viewerKey() {return viewing.current;},allowScadaAck:${allowScadaAck},ackGeneration:${ackGeneration},alarmFeed: serverAlarmFeed(invoke, listen)}});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

function project() {
  const value = structuredClone(sample) as any;
  value.screens
    .find((screen: { id: string }) => screen.id === START)
    .objects.push({
      id: ALARM_BUTTON,
      order: 991,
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

function condition(id: string, display: string, name: string, seq: number) {
  return {
    id,
    display,
    active: display.startsWith("active"),
    acked: display !== "active_unacked" && display !== "returned_unacked",
    occurrence: `occ-${seq}`,
    recurrence: 0,
    delay: null,
    unavailable: null,
    order_key: { generation: 1, seq },
    occurred_at_ms: Date.UTC(2026, 11, 10, 0, 0, seq),
    name,
    message: `${name} の文`,
    severity: "high",
    ackMode: "manual",
  };
}

function snapshot(conditions: unknown[], connectionId = "c") {
  return {
    source: "alarmServer",
    status: {
      instanceId: "i",
      mirrorGeneration: 1,
      connectionId,
      state: "live",
      hasMirror: true,
      current: true,
      lastReceivedMs: 1,
      reason: null,
      alarmSource: "alarmServer",
    },
    connected: true,
    current: true,
    awaiting: null,
    error: null,
    mirror: {
      session: { id: "server", generation: 1 },
      seq: 0,
      hubId: "hub",
      engine: { state: "running" },
      applied: {
        project_id: PROJECT,
        revision: sample.manifest.projectRevision,
        hash: "h",
        applied_at_ms: 1,
        alarms: 2,
      },
      conditions,
    },
    buzzer: "ringing",
    buzzerSound: { kind: "default", fallback: null },
  };
}

const dialog = (page: Page) =>
  page.getByRole("dialog", { name: /^(アラーム一覧|Alarm list)$/ });
const row = (page: Page, id: string) =>
  dialog(page).locator(`[data-alarm-row="${id}"]`);

test("the list shows the server's mirror and follows its changes", async ({
  page,
}) => {
  await serverFeedEntry(page);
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
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot([
      condition(PUMP, "active_unacked", "P-01 server", 1),
      condition(TEMP, "active_acked", "T-01 server", 2),
    ]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();

  const rows = dialog(page).locator("[data-alarm-row]");
  await expect(rows).toHaveCount(2);
  await expect(row(page, PUMP)).toContainText("未確認（発生中）");
  await expect(row(page, PUMP)).toContainText("P-01 server");
  await expect(row(page, TEMP)).toContainText("発生中");
  // ACK は警報サーバーへのログインで送る（P6b-3）。未確認の行は選べる。
  await expect(row(page, PUMP).getByRole("checkbox")).toBeEnabled();
  await expect(row(page, TEMP).getByRole("checkbox")).toBeDisabled();

  // host が順序を当てた change: 次の連番で当たる。
  await page.evaluate((change) => (window as any).__serverAlarm.emit(change), {
    session: { id: "server", generation: 1 },
    seq: 1,
    conditions: {
      [PUMP]: condition(PUMP, "returned_unacked", "P-01 server", 1),
      [TEMP]: null,
    },
    engine: { state: "running" },
    events: [],
  });
  await expect(rows).toHaveCount(1);
  await expect(row(page, PUMP)).toContainText("復帰・未確認");

  // 履歴は server 経由。新しい種類は表の名前で出す（P6b-2c）。
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows),
    [
      ...["session", "scada", "scada"].map((source, i) => ({
        seq: 11 - i,
        event_id: "ack" + i,
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 1, 1),
        kind: "acked",
        actor: "op",
        actor_source: source,
        actor_account_uid: "user1",
        actor_scada_id: i === 1 ? "user2" : null,
        actor_terminal: "T1",
        project_id: PROJECT,
        detail: { user: "forged" },
      })),
      {
        seq: 8,
        event_id: "e8",
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 1, 0),
        kind: "definitionsApplied",
        alarm_id: null,
        project_id: PROJECT,
        detail: {},
      },
    ],
  );
  await dialog(page).getByRole("tab", { name: "履歴" }).click();
  const history = dialog(page).getByRole("table", { name: "警報の履歴" });
  await expect(history.locator("[data-alarm-event]")).toHaveCount(4);
  await expect(history.locator('[data-alarm-event="11"]')).toContainText(
    "op（本人確認済み・ID user1",
  );
  await expect(history.locator('[data-alarm-event="10"]')).toContainText(
    "op（SCADA 申告・ID user2・申告端末 T1",
  );
  await expect(history.locator('[data-alarm-event="9"]')).toContainText(
    "op（SCADA 申告・個人 ID なし・申告端末 T1",
  );
  await expect(history.locator('[data-alarm-event="8"]')).toContainText(
    "定義の適用",
  );
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.queries()),
  ).toEqual([expect.objectContaining({ limit: expect.any(Number) })]);
});

test("a history recreated while paging is read again from the top and says so", async ({
  page,
}) => {
  await serverFeedEntry(page);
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
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot([condition(PUMP, "active_acked", "P-01 server", 1)]),
  );
  const event = (seq: number, id: string) => ({
    seq,
    event_id: `${id}${seq}`,
    wall_time_ms: Date.UTC(2026, 11, 10, 0, 0, 0) + seq * 1000,
    kind: "definitionsApplied",
    alarm_id: null,
    project_id: PROJECT,
    detail: {},
  });
  // 先頭の頁は 100 行で「続きを読む」が出る。
  const old = Array.from({ length: 150 }, (_, i) => event(300 - i, "old"));
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows, "h1"),
    old,
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  await dialog(page).getByRole("tab", { name: "履歴" }).click();
  const history = dialog(page).getByRole("table", { name: "警報の履歴" });
  await expect(history.locator("[data-alarm-event]")).toHaveCount(100);

  // 続きを読む前に、警報サーバーの履歴が作り直された（復元など）。
  const fresh = Array.from({ length: 3 }, (_, i) => event(30 - i, "new"));
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows, "h2"),
    fresh,
  );
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();

  // 古い行は残らず、新しい履歴を先頭から出し、案内が残る。
  await expect(history.locator("[data-alarm-event]")).toHaveCount(3);
  await expect(history.locator('[data-alarm-event="300"]')).toHaveCount(0);
  await expect(dialog(page).locator("[data-history-replaced]")).toHaveText(
    "警報サーバーの履歴が作り直されました（復元など）。先頭から読み直しました。",
  );
  const queries = await page.evaluate(() =>
    (window as any).__serverAlarm.queries(),
  );
  expect(queries.at(-2)).toEqual(expect.objectContaining({ before: 201 }));
  expect(queries.at(-1)).not.toHaveProperty("before");
  expect(queries.at(-1).kind).toEqual(queries[0].kind);
});

async function openPreview(page: Page, value: unknown = project()) {
  await serverFeedEntry(page);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(value)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}

const setSnapshot = (page: Page, value: unknown) =>
  page.evaluate((v) => (window as any).__serverAlarm.setSnapshot(v), value);

test("a list on the screen rereading the history does not hide its recreation from the window", async ({
  page,
}) => {
  const value = project() as any;
  value.manifest.schemaVersion = value.manifest.minRuntimeVersion = "0.38.0";
  value.screens[0].objects.push({
    id: "0199f6aa-0000-7000-8000-00000000e003",
    order: 995,
    x: 0,
    y: 0,
    width: 700,
    height: 200,
    rotation: 0,
    shape: {
      type: "eventList",
      source: "alarmHistory",
      columns: ["time", "kind", "name"],
      style: { fontSize: 14 },
    },
  });
  await page.clock.install();
  await openPreview(page, value);
  await setSnapshot(
    page,
    snapshot([condition(PUMP, "active_acked", "pump", 1)]),
  );
  const events = (seq: number, count: number) =>
    Array.from({ length: count }, (_, i) => ({
      seq: seq - i,
      event_id: String(seq - i),
      wall_time_ms: Date.UTC(2026, 11, 10),
      kind: "definitionsApplied",
      alarm_id: null,
      project_id: PROJECT,
      detail: {},
    }));
  const setHistory = (rows: unknown, id: string) =>
    page.evaluate(
      ([rows, id]) => (window as any).__serverAlarm.setHistory(rows, id),
      [rows, id] as const,
    );
  await setHistory(events(300, 150), "h1");
  await page.clock.runFor(30_000);
  const part = page.locator('[data-event-list="alarmHistory"]');
  await expect(part.locator("[data-alarm-event]")).toHaveCount(100);
  // 下を見ていても、作り直された履歴と前の行を並べない。
  await part.getByRole("group").evaluate((node) => (node.scrollTop = 200));
  await part.getByRole("button", { name: "一覧を開く" }).click();
  const history = dialog(page).locator("[data-alarm-event]");
  await expect(history).toHaveCount(100);
  await setHistory(events(230, 60), "h2");
  await page.clock.runFor(30_000);
  await expect(part.locator("[data-alarm-event]")).toHaveCount(60);
  await expect(history).toHaveCount(100);
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();
  await expect(history).toHaveCount(60);
  await expect(history.first()).toHaveAttribute("data-alarm-event", "230");
  await expect(dialog(page).locator("[data-history-replaced]")).toBeVisible();
  await page.keyboard.press("Escape");

  // 作り直された履歴が空でも、前の行を残さない。
  await part.getByRole("group").evaluate((node) => (node.scrollTop = 200));
  await setHistory([], "h3");
  await page.clock.runFor(30_000);
  await expect(part.locator("[data-alarm-event]")).toHaveCount(0);
  await expect(part).toContainText("該当する警報イベントはありません");
  await setHistory(events(1, 1), "h3");
  await page.clock.runFor(30_000);
  await expect(part.locator("[data-alarm-event]")).toHaveCount(1);
  await expect(part.locator("[data-event-list-new]")).toHaveCount(0);
});

test("a Hub switch during history recovery discards the delayed first page", async ({
  page,
}) => {
  await openPreview(page);
  const first = snapshot([condition(PUMP, "active_acked", "old pump", 1)]);
  await setSnapshot(page, first);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(row(page, PUMP)).toContainText("old pump");
  const events = (seq: number, count: number) =>
    Array.from({ length: count }, (_, i) => ({
      seq: seq - i,
      event_id: String(seq - i),
      wall_time_ms: Date.UTC(2026, 11, 10),
      kind: "definitionsApplied",
      alarm_id: null,
      project_id: PROJECT,
      detail: {},
    }));
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows, "original"),
    events(300, 100),
  );
  const list = dialog(page);
  await list.getByRole("tab", { name: "履歴" }).click();
  const history = list.locator("[data-alarm-event]");
  await expect(history).toHaveCount(100);
  await page.evaluate(
    (rows) => {
      const server = (window as any).__serverAlarm;
      server.setHistory(rows, "restored");
      server.holdHistory();
    },
    events(80, 2),
  );
  await list.getByRole("button", { name: "続きを読む" }).click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__serverAlarm.queries().length),
    )
    .toBe(3);
  await list.getByRole("tab", { name: "現在", exact: true }).click();
  const next = snapshot([condition(PUMP, "active_acked", "new pump", 1)]);
  next.mirror.hubId = "hub-b";
  await setSnapshot(page, next);
  await expect(row(page, PUMP)).toContainText("new pump");
  await page.evaluate(
    (rows) => {
      const server = (window as any).__serverAlarm;
      server.setHistory(rows, "hub-b-history");
      server.releaseHistory();
    },
    events(40, 1),
  );
  await list.getByRole("tab", { name: "履歴" }).click();
  await expect(history).toHaveCount(1);
  await expect(history).toHaveAttribute("data-alarm-event", "40");
  await expect(list.locator("[data-history-replaced]")).toHaveCount(0);
  const queries = await page.evaluate(() =>
    (window as any).__serverAlarm.queries(),
  );
  expect(queries).toHaveLength(4);
  expect(queries[3].before).toBeUndefined();
});

test("history stays across updates but reloads on a connection change with the same Hub", async ({
  page,
}) => {
  await openPreview(page);
  const live = snapshot([condition(PUMP, "active_acked", "pump", 1)]);
  await setSnapshot(page, live);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(row(page, PUMP)).toContainText("pump");
  const list = dialog(page);
  const queries = () =>
    page.evaluate(() => (window as any).__serverAlarm.queries().length);
  await list.getByRole("tab", { name: "履歴" }).click();
  await expect.poll(queries).toBe(1);
  await list.getByRole("tab", { name: "現在", exact: true }).click();
  const newer = snapshot([condition(PUMP, "active_acked", "new name", 2)]);
  await setSnapshot(page, newer);
  await expect(row(page, PUMP)).toContainText("new name");
  await list.getByRole("tab", { name: "履歴" }).click();
  await expect(
    list.getByRole("button", { name: "照会", exact: true }),
  ).toBeEnabled();
  expect(await queries()).toBe(1);
  await page.evaluate(() => (window as any).__serverAlarm.setConnection("c2"));
  await setSnapshot(page, {
    ...newer,
    status: { ...newer.status, connectionId: "c2" },
  });
  await expect.poll(queries).toBe(2);
});

// 窓の履歴に、開いている間の出来事を足す（#480 L1、docs/design/runtime/alarm-labels.md §6.3）。
const historyEvent = (seq: number, kind = "definitionsApplied") => ({
  seq,
  event_id: `e${seq}`,
  wall_time_ms: Date.UTC(2026, 11, 10, 0, 0, 0) + seq * 1000,
  kind,
  alarm_id: null,
  project_id: PROJECT,
  detail: {},
});
const newestFirst = (from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, i) => historyEvent(to - i));
/** 履歴の位置を持つ写し（対応版の警報サーバー）。 */
function placed(seq: number, generation = 1, id = "h") {
  const value = snapshot([condition(PUMP, "active_acked", "pump", 1)]);
  return {
    ...value,
    mirror: {
      ...value.mirror,
      session: { id: "server", generation },
      history: { id, seq },
    },
  };
}
const setHistory = (page: Page, rows: unknown[], id = "h") =>
  page.evaluate(([r, i]) => (window as any).__serverAlarm.setHistory(r, i), [
    rows,
    id,
  ] as const);
const deliver = (page: Page, seq: number, events: unknown[], generation = 1) =>
  page.evaluate((change) => (window as any).__serverAlarm.emit(change), {
    session: { id: "server", generation },
    seq,
    conditions: {},
    engine: { state: "running" },
    events,
  });
const historyCalls = (page: Page): Promise<any[]> =>
  page.evaluate(() => (window as any).__serverAlarm.queries());
const shownSeqs = (page: Page) =>
  dialog(page)
    .locator("[data-alarm-event]")
    .evaluateAll((rows) =>
      rows.map((r) => Number(r.getAttribute("data-alarm-event"))),
    );
const seqsDown = (from: number, to: number) =>
  newestFirst(from, to).map((row) => row.seq);
async function openHistory(page: Page) {
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await dialog(page).getByRole("tab", { name: "履歴" }).click();
}

test("the open history adds the delivered events, without a gap or a repeat from the first read", async ({
  page,
}) => {
  await openPreview(page);
  // 履歴の口は、写しより 1 件先まで進んでいる。
  await setHistory(page, newestFirst(38, 41));
  await setSnapshot(page, placed(40));
  await page.evaluate(() => (window as any).__serverAlarm.holdHistory(true));
  await openHistory(page);
  await expect.poll(() => historyCalls(page)).toHaveLength(1);
  // 最初の頁を待つ間に届いた。
  await deliver(page, 1, [historyEvent(41)]);
  await page.evaluate(() => (window as any).__serverAlarm.releaseHistory());
  await expect.poll(() => shownSeqs(page)).toEqual([41, 40, 39, 38]);
  await deliver(page, 2, [historyEvent(42), historyEvent(43, "occurred")]);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(38, 43));
  const calls = await historyCalls(page);
  expect(calls).toHaveLength(1);
  expect(calls[0].before).toBe(41);
});

test("only the events of the query are added, and none to a query with an end", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  const list = dialog(page);
  const search = list.getByRole("button", { name: "照会", exact: true });
  await list
    .locator("#alarm-list-panel-history select")
    .selectOption("definitionsApplied");
  await page.evaluate(() => (window as any).__serverAlarm.holdHistory(true));
  await search.click();
  // 照会を待つ間に、別の種類の出来事が届いた。
  await expect.poll(() => historyCalls(page)).toHaveLength(2);
  await deliver(page, 1, [historyEvent(41, "occurred")]);
  await page.evaluate(() => (window as any).__serverAlarm.releaseHistory());
  await deliver(page, 2, [historyEvent(42), historyEvent(43, "occurred")]);
  await expect.poll(() => shownSeqs(page)).toEqual([42, 40, 39]);

  await list.getByLabel("終了（ローカル時刻）").fill("2027-01-01T00:00:01");
  await search.click();
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  await deliver(page, 3, [historyEvent(44)]);
  // 後の写しが画面に入るまで待ってから、足していないことを見る。
  const later = placed(44, 2);
  await setSnapshot(page, {
    ...later,
    mirror: {
      ...later.mirror,
      conditions: [condition(PUMP, "active_acked", "later name", 2)],
    },
  });
  await expect(row(page, PUMP)).toContainText("later name");
  expect(await shownSeqs(page)).toEqual([40, 39]);
  expect((await historyCalls(page)).at(-1)).not.toHaveProperty("before");
});

test("a break shows that the list stopped, and what was missed is read and joined", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(31, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(31, 40));
  const stopped = dialog(page).locator("[data-history-progress]");
  await expect(stopped).toHaveCount(0);
  await setSnapshot(page, { ...placed(40), connected: false, current: false });
  await expect(stopped).toHaveText(
    "更新が止まっています。つながると、間の出来事から続けて足します。",
  );
  // 100 件を超える出来事が起きた後に戻った。
  await setHistory(page, newestFirst(31, 190));
  await setSnapshot(page, placed(190, 2));
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(31, 190));
  await expect(stopped).toHaveCount(0);
  await deliver(page, 1, [historyEvent(191)], 2);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(31, 191));
  expect((await historyCalls(page)).slice(1).map((q) => q.before)).toEqual([
    191, 91,
  ]);

  // 読み切れない長さなら、間の空いた表にせず、続きを読めるようにする。
  await setHistory(page, newestFirst(31, 900));
  await setSnapshot(page, placed(900, 3));
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(401, 900));
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(301, 900));
});

test("a failed join is not repeated at once, and the history can be read by hand", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  await setHistory(page, newestFirst(39, 45));
  await page.evaluate(() => (window as any).__serverAlarm.failNextHistory());
  await setSnapshot(page, placed(45, 2));
  const list = dialog(page);
  await expect(list.locator("[data-history-progress]")).toBeVisible();
  await deliver(page, 1, [historyEvent(46)], 2);
  expect(await historyCalls(page)).toHaveLength(2);
  expect(await shownSeqs(page)).toEqual([40, 39]);
  await setHistory(page, newestFirst(39, 46));
  await list.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(39, 46));
  await expect(list.locator("[data-history-progress]")).toHaveCount(0);
});

test("a recreated history replaces the rows, even while the mirror is still the old one", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  // 履歴の口が先に新しくなった。写しの位置では読めないので、位置なしで読む。
  await setHistory(page, newestFirst(1, 3), "new");
  const list = dialog(page);
  await list.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => shownSeqs(page)).toEqual([3, 2, 1]);
  await deliver(page, 1, [historyEvent(41)]);
  await setSnapshot(page, placed(3, 2, "new"));
  await expect.poll(() => historyCalls(page)).toHaveLength(4);
  await deliver(page, 1, [historyEvent(4)], 2);
  await expect.poll(() => shownSeqs(page)).toEqual([4, 3, 2, 1]);

  // 開いている間に写しの履歴が替わった。
  await setHistory(page, newestFirst(1, 2), "newer");
  await setSnapshot(page, placed(2, 3, "newer"));
  await expect.poll(() => shownSeqs(page)).toEqual([2, 1]);
  await expect(list.locator("[data-history-replaced]")).toContainText(
    "先頭から読み直しました",
  );
});

test("the rows do not move while reading below the top", async ({ page }) => {
  await openPreview(page);
  await setHistory(page, newestFirst(1, 200));
  await setSnapshot(page, placed(200));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(101, 200));
  const table = dialog(page).getByRole("table", { name: "警報の履歴" });
  const scrollTo = (top: number) =>
    table.evaluate((t, y) => (t.parentElement!.scrollTop = y), top);
  await scrollTo(300);
  await expect
    .poll(() => table.evaluate((t) => t.parentElement!.scrollTop))
    .toBe(300);
  await deliver(page, 1, [historyEvent(201), historyEvent(202)]);
  const fresh = dialog(page).locator("[data-history-new]");
  await expect(fresh).toHaveText("新しい出来事 2 件");
  expect((await shownSeqs(page))[0]).toBe(200);
  // 下を見たまま続きを読める。
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(1, 200));
  await expect(fresh).toHaveText("新しい出来事 2 件");
  await fresh.click();
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(1, 202));
  await expect(fresh).toHaveCount(0);
});

test("a failed reload of a recreated history is tried again after a while", async ({
  page,
}) => {
  await page.clock.install();
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  await setHistory(page, newestFirst(1, 3), "new");
  await page.evaluate(() => (window as any).__serverAlarm.failNextHistory());
  await setSnapshot(page, placed(3, 2, "new"));
  await expect.poll(() => historyCalls(page)).toHaveLength(2);
  await expect(dialog(page).getByRole("alert")).toBeVisible();
  // すぐには繰り返さない。待つ間に届いた出来事も、読み直せた後に抜けない。
  await deliver(page, 1, [historyEvent(4)], 2);
  expect(await historyCalls(page)).toHaveLength(2);
  expect(await shownSeqs(page)).toEqual([]);
  await setHistory(page, newestFirst(1, 4), "new");
  await page.clock.fastForward(31_000);
  await expect.poll(() => shownSeqs(page)).toEqual([4, 3, 2, 1]);
  await expect(dialog(page).locator("[data-history-replaced]")).toContainText(
    "先頭から読み直しました",
  );
  await deliver(page, 2, [historyEvent(5)], 2);
  await expect.poll(() => shownSeqs(page)).toEqual([5, 4, 3, 2, 1]);
  expect(await historyCalls(page)).toHaveLength(3);
});

test("a break too long to join while reading below starts the list again from the top", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(1, 200));
  await setSnapshot(page, placed(200));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(101, 200));
  const table = dialog(page).getByRole("table", { name: "警報の履歴" });
  const top = () => table.evaluate((t) => t.parentElement!.scrollTop);
  await table.evaluate((t) => (t.parentElement!.scrollTop = 300));
  await expect.poll(top).toBe(300);
  // 下を見ていることを、行が動かないことで確かめてから切る。
  await deliver(page, 1, [historyEvent(201)]);
  await expect(dialog(page).locator("[data-history-new]")).toBeVisible();
  await setHistory(page, newestFirst(1, 900));
  await setSnapshot(page, placed(900, 2));
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(401, 900));
  await expect.poll(top).toBe(0);
  await dialog(page).getByRole("button", { name: "続きを読む" }).click();
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(301, 900));
});

test("the list says it is not complete until the missed events are joined", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(31, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(31, 40));
  const progress = dialog(page).locator("[data-history-progress]");
  await setSnapshot(page, { ...placed(40), connected: false, current: false });
  await expect(progress).toHaveAttribute("data-history-progress", "stopped");
  await setHistory(page, newestFirst(31, 190));
  await page.evaluate(() => (window as any).__serverAlarm.holdHistory(true));
  await setSnapshot(page, placed(190, 2));
  await expect.poll(() => historyCalls(page)).toHaveLength(2);
  await expect(progress).toHaveText(
    "つながりました。間の出来事を読み込んでいます。",
  );
  expect(await shownSeqs(page)).toEqual(seqsDown(31, 40));
  // 2 頁目を待つ間も消えない。
  await page.evaluate(() => {
    const server = (window as any).__serverAlarm;
    server.holdHistory(true);
    server.releaseHistory();
  });
  await expect.poll(() => historyCalls(page)).toHaveLength(3);
  await expect(progress).toHaveAttribute("data-history-progress", "filling");
  await page.evaluate(() => (window as any).__serverAlarm.releaseHistory());
  await expect.poll(() => shownSeqs(page)).toEqual(seqsDown(31, 190));
  await expect(progress).toHaveCount(0);
});

test("without a place in the history, the window reads only when asked", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, snapshot([]));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  await deliver(page, 1, [historyEvent(41)]);
  await setHistory(page, newestFirst(39, 41));
  expect(await shownSeqs(page)).toEqual([40, 39]);
  await expect(dialog(page).locator("[data-history-progress]")).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => shownSeqs(page)).toEqual([41, 40, 39]);
  expect((await historyCalls(page)).every((q) => !("before" in q))).toBe(true);
});

test("an alarm server put back to an older version stops the adding without a false notice", async ({
  page,
}) => {
  await openPreview(page);
  await setHistory(page, newestFirst(39, 40));
  await setSnapshot(page, placed(40));
  await openHistory(page);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39]);
  const stopped = dialog(page).locator("[data-history-progress]");
  await setSnapshot(page, { ...placed(40), connected: false, current: false });
  await expect(stopped).toBeVisible();
  const older = snapshot([condition(PUMP, "active_acked", "older", 1)]);
  older.mirror.session.generation = 2;
  await setSnapshot(page, older);
  await expect(row(page, PUMP)).toContainText("older");
  await expect(stopped).toHaveCount(0);
  await deliver(page, 1, [historyEvent(41)], 2);
  expect(await shownSeqs(page)).toEqual([40, 39]);
  expect(await historyCalls(page)).toHaveLength(1);
});

test("the reasons the mirror is not current are shown in two levels (P6b-2c)", async ({
  page,
}) => {
  await openPreview(page);
  const live = snapshot([condition(PUMP, "active_unacked", "P-01 server", 1)]);
  await setSnapshot(page, {
    ...live,
    status: { ...live.status, state: "alarm_key_invalid", current: false },
  });
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  const engineRow = dialog(page).locator("[data-alarm-engine-row]");
  await expect(engineRow).toContainText(
    "scada-server から警報サーバーに届きません（最終受信",
  );
  await expect(engineRow).toContainText("警報サーバーの読む鍵が無効です");
  // 前の写しは残す（今の状態のようには見せない）。
  await expect(row(page, PUMP)).toContainText("P-01 server");

  // この端末の取り直し中。
  await setSnapshot(page, { ...live, current: false, awaiting: "resyncing" });
  await expect(engineRow).toContainText(
    "この端末で警報の写しを取り直しています",
  );

  // 端末が scada-server に届かない。
  await setSnapshot(page, { ...live, connected: false, current: false });
  await expect(engineRow).toContainText("scada-server に接続できません");
});

test("a miss on this terminal is noticed until the history is opened (P6b-2c)", async ({
  page,
}) => {
  await openPreview(page);
  const live = {
    ...snapshot([condition(PUMP, "active_unacked", "P-01 server", 1)]),
    missed: 0,
    missedGaps: [],
  };
  // host が決めた取りこぼしの間（始めは取りこぼしの前の最後の frame）。
  // 端末の時計は警報サーバーより 2 分進んでいる（#547 オーナー）。
  const fromMs = Date.UTC(2026, 11, 10, 1, 2, 50);
  const toMs = Date.UTC(2026, 11, 10, 1, 3, 10);
  // 取りこぼした発生は警報サーバーの時計で 01:00:55（端末の間の外）。
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows),
    [
      {
        seq: 9,
        event_id: "e9",
        wall_time_ms: Date.UTC(2026, 11, 10, 1, 0, 55),
        kind: "occurred",
        alarm_id: PUMP,
        project_id: PROJECT,
        detail: {},
      },
    ],
  );
  await setSnapshot(page, live);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(row(page, PUMP)).toBeVisible();
  const notice = dialog(page).locator("[data-alarm-missed]");
  await expect(notice).toHaveCount(0);

  // 取りこぼして取り直し中: まだ案内しない（理由は Engine の行）。
  await setSnapshot(page, {
    ...live,
    missed: 1,
    missedGaps: [{ count: 1, fromMs, toMs: null }],
    current: false,
    awaiting: "resyncing",
  });
  await expect(dialog(page).locator("[data-alarm-engine-row]")).toBeVisible();
  // 回復した: 案内が残る。
  await setSnapshot(page, {
    ...live,
    missed: 1,
    missedGaps: [{ count: 1, fromMs, toMs }],
  });
  await expect(notice).toContainText(
    "この端末で警報の知らせを取りこぼしました",
  );
  await expect(dialog(page).locator("[data-alarm-engine-row]")).toHaveCount(0);

  // 窓を閉じて開き直しても残る（消すか履歴を開くまで）。
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(notice).toBeVisible();
  await notice.getByRole("button", { name: "警報履歴を開く" }).click();
  await expect(notice).toHaveCount(0);
  await expect(dialog(page).getByRole("tab", { name: "履歴" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
  const query = (
    await page.evaluate(() => (window as any).__serverAlarm.queries())
  ).at(-1);
  // 時計のずれで漏らさないよう、期間で絞らずに照会し、取りこぼした発生が出る。
  expect(query).not.toHaveProperty("from");
  expect(query).not.toHaveProperty("to");
  await expect(
    dialog(page)
      .getByRole("table", { name: "警報の履歴" })
      .locator('[data-alarm-event="9"]'),
  ).toBeVisible();
});

test("a returned alarm keeps the outage mark on a fresh mirror read", async ({
  page,
}) => {
  await openPreview(page);
  await setSnapshot(
    page,
    snapshot([
      {
        ...condition(PUMP, "returned_unacked", "P-01 server", 2),
        changedWhileUnavailable: true,
      },
    ]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const mark = row(page, PUMP).locator("[data-changed-while-unavailable]");
  await expect(mark).toHaveText("監視できない間に変化");
  await setSnapshot(
    page,
    snapshot([condition(PUMP, "active_unacked", "P-01 server", 3)]),
  );
  await expect(row(page, PUMP)).toContainText("発生中");
  await expect(mark).toHaveCount(0);
});

test("a row changed while unavailable is marked (P6b-2c)", async ({ page }) => {
  await openPreview(page);
  await setSnapshot(
    page,
    snapshot([condition(PUMP, "normal", "P-01 server", 1)]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  await page.evaluate((change) => (window as any).__serverAlarm.emit(change), {
    session: { id: "server", generation: 1 },
    seq: 1,
    conditions: { [PUMP]: condition(PUMP, "active_unacked", "P-01 server", 2) },
    engine: { state: "running" },
    events: [
      {
        seq: 3,
        event_id: "e3",
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 0, 2),
        kind: "occurred",
        alarm_id: PUMP,
        detail: { kind: "occurred", changedWhileUnavailable: true },
      },
    ],
  });
  const mark = row(page, PUMP).locator("[data-changed-while-unavailable]");
  await expect(mark).toHaveText("監視できない間に変化");
  await expect(mark).toHaveAttribute(
    "title",
    /評価できない間に状態が変わりました/,
  );
});

const login = (page: Page) =>
  page.getByRole("dialog", { name: "警報サーバーへのログイン" });

test("switching the account closes the login dialog, and the previous one's answer does not touch the next", async ({
  page,
}) => {
  await openPreview(page);
  await setSnapshot(
    page,
    snapshot([condition(PUMP, "active_unacked", "P-01 server", 1)]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const open = () =>
    dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  const user = login(page).getByLabel("利用者名");
  const password = login(page).getByLabel("パスワード");
  const submit = login(page).getByRole("button", {
    name: "ログイン",
    exact: true,
  });
  const viewer = (name: string) =>
    page.evaluate((name) => (window as any).__login(name), name);

  // 送る前: 小窓を閉じ、入れた利用者名とパスワードを残さない。
  await open();
  await user.fill("op");
  await password.fill("pw");
  await viewer("b");
  await expect(login(page)).toBeHidden();
  await open();
  await expect(user).toHaveValue("");
  await expect(password).toHaveValue("");
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.logins()),
  ).toEqual([]);

  // 送信中: 断られた応答も通った応答も、次の人の小窓を変えない。
  for (const [secret, next] of [
    ["wrong", "c"],
    ["pw", "d"],
  ]) {
    await user.fill("op");
    await password.fill(secret);
    await page.evaluate(() => (window as any).__serverAlarm.holdNextLogin());
    await submit.click();
    await expect(submit).toBeDisabled();
    await viewer(next);
    await expect(login(page)).toBeHidden();
    await open();
    await user.fill("boss");
    await password.fill("typed");
    await expect(submit).toBeEnabled();
    await page.evaluate(async () => {
      (window as any).__serverAlarm.releaseLogin();
      await new Promise((done) => setTimeout(done, 100));
    });
    await expect(login(page)).toBeVisible();
    await expect(login(page).getByRole("alert")).toHaveCount(0);
    await expect(user).toHaveValue("boss");
    await expect(password).toHaveValue("typed");
    await expect(submit).toBeEnabled();
  }
});

test("an ACK without a login asks for one and sends only on the next press (P6b-3)", async ({
  page,
}) => {
  await serverFeedEntry(page);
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
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot([
      condition(PUMP, "active_unacked", "P-01 server", 1),
      condition(TEMP, "returned_unacked", "T-01 server", 2),
    ]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  const ackAll = dialog(page).getByRole("button", {
    name: ACK_SHOWN,
    exact: true,
  });
  const acks = () => page.evaluate(() => (window as any).__serverAlarm.acks());

  // ログインが無い: 小窓だけを出し、何も送らない。
  await ackAll.click();
  await expect(login(page)).toBeVisible();
  expect(await acks()).toEqual([]);

  // 違うパスワードは小窓の中で知らせる。
  await login(page).getByLabel("利用者名").fill("op");
  await login(page).getByLabel("パスワード").fill("wrong");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect(login(page).getByRole("alert")).toHaveText(
    "利用者名かパスワードが違います。",
  );

  await login(page).getByLabel("パスワード").fill("pw");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect(login(page)).toBeHidden();
  await expect(dialog(page).locator("[data-alarm-session]")).toContainText(
    "警報サーバー: ログイン中 op",
  );
  // ログインの後も ACK は自動で送らない。
  expect(await acks()).toEqual([]);
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.logins()),
  ).toEqual([
    { username: "op", need: "ack" },
    { username: "op", need: "ack" },
  ]);

  // もう一度押すと、見えている未確認の回だけを写しの接続で 1 回送る。
  await ackAll.click();
  await expect.poll(acks).toEqual([
    {
      connectionId: "c",
      items: [
        { id: TEMP, occurrence: "occ-2", recurrence: 0 },
        { id: PUMP, occurrence: "occ-1", recurrence: 0 },
      ],
    },
  ]);
  // 受理は文を出さない。
  await expect(dialog(page).locator("[data-alarm-ack-results]")).toHaveCount(0);

  // ログインが切れた: 知らせてログインを捨て、ACK は送り直さない。
  await page.evaluate(() =>
    (window as any).__serverAlarm.expireNextAck("alarm_session_expired"),
  );
  await ackAll.click();
  await expect(dialog(page).getByRole("alert")).toContainText(
    "ログインが切れました",
  );
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
  expect(await acks()).toHaveLength(2);
  // 次に押すとまた小窓から（送らない）。
  await ackAll.click();
  await expect(login(page)).toBeVisible();
  expect(await acks()).toHaveLength(2);
  await login(page)
    .getByRole("button", { name: "キャンセル", exact: true })
    .click();
  await expect(login(page)).toBeHidden();

  // ログアウトの釦は一覧の窓の上にある。
  await page.evaluate(() => (window as any).__serverAlarm.expireNextAck(null));
  await ackAll.click();
  await login(page).getByLabel("利用者名").fill("op");
  await login(page).getByLabel("パスワード").fill("pw");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect(login(page)).toBeHidden();
  await dialog(page)
    .getByRole("button", { name: "ログアウト", exact: true })
    .click();
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
  expect(await acks()).toHaveLength(2);
});

async function openServerList(
  page: Page,
  conditions: unknown[],
  scadaAck = false,
  embedded = false,
  allowScadaAck = true,
  ackGeneration?: number,
  ackOnSilence = false,
  staleDefinitions = false,
) {
  await serverFeedEntry(page, allowScadaAck, ackGeneration);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  const configured = project();
  if (ackOnSilence) configured.alarms.definitions[1].ackOnSilence = true;
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(configured)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const initial = snapshot(conditions);
  if (ackOnSilence && !staleDefinitions) {
    initial.mirror.applied.hash = await page.evaluate(async (definitions) => {
      const path = "/src/lib/alarm-list/silence.ts";
      const { alarmDefinitionsFingerprint } = await import(path);
      return alarmDefinitionsFingerprint(definitions);
    }, configured.alarms.definitions);
  }
  await setSnapshot(page, {
    ...initial,
    embedded,
    status: { ...initial.status, scadaAck },
  });
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
}

test("I8 denied account cannot open the ACK login or select an alarm", async ({
  page,
}) => {
  await openServerList(
    page,
    [condition(PUMP, "active_unacked", "P-01 server", 1)],
    true,
    false,
    false,
  );
  const list = dialog(page);
  await expect(list.locator("[data-alarm-ack-denied]")).toBeVisible();
  await expect(list.getByRole("button", { name: /ACK/ })).toHaveCount(0);
  await expect(list.locator("[data-alarm-row] input")).toBeDisabled();
  await expect(list.getByRole("tab", { name: "履歴" })).toBeEnabled();
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.logins()),
  ).toEqual([]);
});

for (const [label, embedded, generation] of [
  ["server", true, undefined],
  ["client", false, undefined],
  ["operator", false, 42],
] as const) {
  test(
    "I8 one click ACK without a login dialog: " + label,
    async ({ page }) => {
      await openServerList(
        page,
        [condition(PUMP, "active_unacked", "P-01 server", 1)],
        true,
        embedded,
        true,
        generation,
      );
      const list = dialog(page);
      await expect(list.locator("[data-ack-terminal]")).toHaveCount(
        generation === undefined ? 1 : 0,
      );
      await list.getByRole("button", { name: ACK_SHOWN }).click();
      await expect
        .poll(() =>
          page.evaluate(() => (window as any).__serverAlarm.ackGenerations()),
        )
        .toEqual([
          generation === undefined ? "viewer" : { account: generation },
        ]);
      expect(
        await page.evaluate(() => (window as any).__serverAlarm.logins()),
      ).toEqual([]);
      await expect(
        page.getByRole("dialog", { name: "SCADA の確認者" }),
      ).toHaveCount(0);
    },
  );
}
test("I8 reconnect replaces the old occurrence without replaying an ACK", async ({
  page,
}) => {
  const old = [condition(PUMP, "active_unacked", "P-01 old", 1)];
  await openServerList(page, old, true);
  const ack = dialog(page).getByRole("button", {
    name: ACK_SHOWN,
    exact: true,
  });
  const selected = dialog(page).getByRole("button", {
    name: "選んだ警報を ACK",
    exact: true,
  });
  const engine = dialog(page).locator("[data-alarm-engine-row]");
  const acks = () => page.evaluate(() => (window as any).__serverAlarm.acks());
  await row(page, PUMP).getByRole("checkbox").check();
  await expect(selected).toBeEnabled();
  const live = snapshot(old);
  const status = { ...live.status, scadaAck: true };
  await setSnapshot(page, {
    ...live,
    status: { ...status, state: "alarm_key_invalid", current: false },
  });
  await expect(engine).toContainText("警報サーバーの読む鍵が無効です");
  await expect(ack).toBeDisabled();
  await expect(selected).toBeDisabled();
  await expect(row(page, PUMP)).toContainText("P-01 old");

  await setSnapshot(page, {
    ...live,
    status: { ...status, state: "disconnected", current: false },
  });
  await expect(engine).toContainText(
    "scada-server から警報サーバーに届きません",
  );
  await expect(ack).toBeDisabled();
  await expect(selected).toBeDisabled();
  await setSnapshot(page, {
    ...live,
    status,
    connected: false,
    current: false,
  });
  await expect(engine).toContainText("scada-server に接続できません");
  await expect(ack).toBeDisabled();
  await setSnapshot(page, {
    ...live,
    status,
    current: false,
    awaiting: "resyncing",
  });
  await expect(engine).toContainText("この端末で警報の写しを取り直しています");
  await expect(ack).toBeDisabled();
  await setSnapshot(page, { ...live, status });
  await expect(ack).toBeEnabled();
  await expect(row(page, PUMP).getByRole("checkbox")).not.toBeChecked();
  const fresh = snapshot([condition(PUMP, "active_unacked", "P-01 new", 2)]);
  await setSnapshot(page, {
    ...fresh,
    status: { ...status, mirrorGeneration: 2 },
  });
  await expect(row(page, PUMP)).toContainText("P-01 new");
  await expect(row(page, PUMP).getByRole("checkbox")).not.toBeChecked();
  await expect(selected).toBeDisabled();
  await expect(ack).toBeEnabled();
  expect(await acks()).toEqual([]);
  await ack.click();
  await expect.poll(acks).toEqual([
    {
      connectionId: "c",
      items: [{ id: PUMP, occurrence: "occ-2", recurrence: 0 }],
    },
  ]);
});

async function logIn(page: Page) {
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await login(page).getByLabel("利用者名").fill("op");
  await login(page).getByLabel("パスワード").fill("pw");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect(login(page)).toBeHidden();
}

test("a new server instance replaces the old alarm and a Hub mismatch hides it until recovery", async ({
  page,
}) => {
  await openServerList(
    page,
    [condition(PUMP, "active_unacked", "P-01 before restart", 1)],
    true,
  );
  const list = dialog(page);
  const ack = list.getByRole("button", { name: ACK_SHOWN });
  const engine = list.locator("[data-alarm-engine-row]");
  const rowSelection = row(page, PUMP).getByRole("checkbox");
  await rowSelection.check();

  const old = snapshot([
    condition(PUMP, "active_unacked", "P-01 before restart", 1),
  ]);
  await setSnapshot(page, {
    ...old,
    status: { ...old.status, scadaAck: true },
    connected: false,
    current: false,
  });
  await expect(engine).toContainText("scada-server に接続できません");
  await expect(ack).toBeDisabled();

  const returned = snapshot([
    condition(PUMP, "returned_unacked", "P-01 after restart", 1),
  ]);
  const restarted = {
    ...returned,
    // The desktop host advances its view session when it installs a new mirror.
    mirror: {
      ...returned.mirror,
      session: { ...returned.mirror.session, generation: 2 },
    },
  };
  const status = {
    ...restarted.status,
    instanceId: "restarted",
    scadaAck: true,
  };
  await setSnapshot(page, { ...restarted, status });
  await expect(row(page, PUMP)).toHaveAttribute(
    "data-alarm-state",
    "returnedUnacked",
  );
  await expect(rowSelection).not.toBeChecked();
  await expect(ack).toBeEnabled();

  await setSnapshot(page, {
    ...restarted,
    status: {
      ...status,
      state: "alarm_hub_mismatch",
      hasMirror: false,
      current: false,
      lastReceivedMs: null,
    },
    current: false,
    mirror: null,
  });
  const mismatch = list
    .getByRole("status")
    .filter({ hasText: "警報サーバーは別の設備（Hub）用です" });
  await expect(mismatch).toBeVisible();
  await expect(row(page, PUMP)).toHaveCount(0);
  await expect(ack).toBeDisabled();

  await setSnapshot(page, {
    ...restarted,
    status: { ...status, mirrorGeneration: 2 },
    mirror: {
      ...restarted.mirror,
      session: { ...restarted.mirror.session, generation: 3 },
    },
  });
  await expect(mismatch).toHaveCount(0);
  await expect(row(page, PUMP)).toContainText("P-01 after restart");
  await expect(ack).toBeEnabled();
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.acks()),
  ).toEqual([]);
});

test("a selection on the old connection's display is never sent to the new one (#548)", async ({
  page,
}) => {
  const rows = [condition(PUMP, "active_unacked", "P-01 server", 1)];
  await openServerList(page, rows);
  await logIn(page);
  const acks = () => page.evaluate(() => (window as any).__serverAlarm.acks());
  const selectedAck = dialog(page).getByRole("button", {
    name: "選んだ警報を ACK",
    exact: true,
  });
  await row(page, PUMP).getByRole("checkbox").check();
  await expect(selectedAck).toBeEnabled();

  // server が接続 c2 へ替わり、同じ id・同じ回の行の c2 の写しが見えた。
  await page.evaluate(() => (window as any).__serverAlarm.setConnection("c2"));
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot(rows, "c2"),
  );
  // 古い表示で選んだ回は捨てる。押しても何も送らない。
  await expect(row(page, PUMP).getByRole("checkbox")).not.toBeChecked();
  await expect(selectedAck).toBeDisabled();
  expect(await acks()).toEqual([]);

  // 新しい表示の行は、その写しの接続 c2 で送る（古い c1 の id は使わない）。
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await expect.poll(acks).toEqual([
    {
      connectionId: "c2",
      items: [{ id: PUMP, occurrence: "occ-1", recurrence: 0 }],
    },
  ]);
});

test("a connection switch closes an open login dialog and sends no password (#548 Codex)", async ({
  page,
}) => {
  const rows = [condition(PUMP, "active_unacked", "P-01 server", 1)];
  await openServerList(page, rows);
  const logins = () =>
    page.evaluate(() => (window as any).__serverAlarm.logins());
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await login(page).getByLabel("利用者名").fill("op");
  await login(page).getByLabel("パスワード").fill("pw");

  // 送る前に Editor が警報サーバーの接続を c2 へ替え、c2 の写しが見えた。
  await page.evaluate(() => (window as any).__serverAlarm.setConnection("c2"));
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot(rows, "c2"),
  );
  // 小窓は閉じ、入れたパスワードはどこへも送らない。
  await expect(login(page)).toBeHidden();
  expect(await logins()).toEqual([]);

  // 開き直すとパスワードは空で、新しい接続 c2 へだけ送る。
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await expect(login(page).getByLabel("パスワード")).toHaveValue("");
  await login(page).getByLabel("パスワード").fill("pw");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect(login(page)).toBeHidden();
  expect(await logins()).toEqual([{ username: "op", need: "ack" }]);
});

test("a press under user A after B logged in elsewhere is refused, not recorded under B (#548)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  await logIn(page);
  const session = dialog(page).locator("[data-alarm-session]");
  await expect(session).toContainText("ログイン中 op");

  // 別の窓で B がログインした。この画面への知らせはまだ届いていない。
  await page.evaluate(() =>
    (window as any).__serverAlarm.switchUserQuietly("boss"),
  );
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  // A の番号で送られ、host が断る（B の名で記録しない）。画面は今のログインを読み直す。
  await expect(dialog(page).getByRole("alert")).toContainText(
    "ログインしている人が変わりました",
  );
  await expect(session).toContainText("ログイン中 boss");
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.ackGenerations()),
  ).toEqual([1]);
});

test("closing the last list window logs the session out; the next opener sees no login (#548 Q3)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  const harness = (name: "viewers" | "logouts") =>
    page.evaluate((n) => (window as any).__serverAlarm[n](), name);
  await expect.poll(() => harness("viewers")).toBe(1);
  await logIn(page);
  await expect(dialog(page).locator("[data-alarm-session]")).toContainText(
    "ログイン中 op",
  );

  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await expect.poll(() => harness("viewers")).toBe(0);
  expect(await harness("logouts")).toBe(1);

  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
  expect(await harness("logouts")).toBe(1);
});

test("a login answer that comes after another window's logout is not shown (#548)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  await page.evaluate(() =>
    (window as any).__serverAlarm.logoutBeforeNextAnswer(),
  );
  await logIn(page);
  // 応答は古い。画面は今のセッション（無し）を読み直し、ログイン中と出さない。
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
});

test("a slow read of the session does not bring back a login logged out meanwhile (#548)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  await page.evaluate(() =>
    (window as any).__serverAlarm.logoutWhileNextRead(),
  );
  await logIn(page);
  // ログインの後の読み直しは op を読んだが、応答より先にログアウトが知らされた。
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
});

test("a logout answer does not erase B logged in elsewhere meanwhile (#548)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  await logIn(page);
  const session = dialog(page).locator("[data-alarm-session]");
  await expect(session).toContainText("ログイン中 op");
  await page.evaluate(() =>
    (window as any).__serverAlarm.loginElsewhereDuringLogout(),
  );
  await session.getByRole("button", { name: "ログアウト" }).click();
  await expect(session).toContainText("ログイン中 boss");
});

test("a read begun before the last list closed is not shown after reopening (#548)", async ({
  page,
}) => {
  await openServerList(page, [
    condition(PUMP, "active_unacked", "P-01 server", 1),
  ]);
  const harness = (name: string) =>
    page.evaluate((n) => (window as any).__serverAlarm[n](), name);
  // ログインの後の読み直し（op を読む）の応答を止めたまま、最後の一覧を閉じる。
  await harness("holdNextRead");
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await login(page).getByLabel("利用者名").fill("op");
  await login(page).getByLabel("パスワード").fill("pw");
  await login(page)
    .getByRole("button", { name: "ログイン", exact: true })
    .click();
  await expect
    .poll(() => harness("logins").then((l: unknown[]) => l.length))
    .toBe(1);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await expect.poll(() => harness("logouts")).toBe(1);
  // 開き直した一覧はログイン無しを読み、その後に古い op の応答が届く。
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  await harness("releaseRead");
  await page.waitForTimeout(200);
  await expect(dialog(page).locator("[data-alarm-session]")).toHaveCount(0);
});

test("an ACK answer that comes after a connection switch is not shown (#548 Codex)", async ({
  page,
}) => {
  const rows = [condition(PUMP, "active_unacked", "P-01 server", 1)];
  await openServerList(page, rows);
  await logIn(page);
  const harness = (name: string, arg?: unknown) =>
    page.evaluate(([n, a]) => (window as any).__serverAlarm[n as string](a), [
      name,
      arg,
    ] as const);
  // 接続 c の ACK の応答（既に確認済み）を止めたまま、c2 へ替わる。
  await harness("holdNextAck", "already_acknowledged");
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await expect
    .poll(() => harness("acks").then((a: unknown[]) => a.length))
    .toBe(1);
  await harness("setConnection", "c2");
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot(rows, "c2"),
  );
  await harness("releaseAck");
  await page.waitForTimeout(200);
  // c の結果を c2 の同じ ID の行の横に出さない。
  await expect(dialog(page).locator("[data-alarm-ack-results]")).toHaveCount(0);
  await expect(dialog(page)).not.toContainText("既に確認済みです");
});

test("an ACK refusal of the old connection is not shown after a switch (#548)", async ({
  page,
}) => {
  const rows = [condition(PUMP, "active_unacked", "P-01 server", 1)];
  await openServerList(page, rows);
  await logIn(page);
  const harness = (name: string, arg?: unknown) =>
    page.evaluate(([n, a]) => (window as any).__serverAlarm[n as string](a), [
      name,
      arg,
    ] as const);
  const toC2 = async () => {
    await harness("setConnection", "c2");
    await page.evaluate(
      (value) => (window as any).__serverAlarm.setSnapshot(value),
      snapshot(rows, "c2"),
    );
  };
  const refusal = "ログインしている人が変わりました";

  // 表示中の誤りは、接続が替わると消える。
  await harness("switchUserQuietly", "boss");
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await expect(dialog(page)).toContainText(refusal);
  await toC2();
  await expect(dialog(page)).not.toContainText(refusal);
});

test("an ACK refusal whose session read outlives a switch is not shown (#548)", async ({
  page,
}) => {
  const rows = [condition(PUMP, "active_unacked", "P-01 server", 1)];
  await openServerList(page, rows);
  await logIn(page);
  const harness = (name: string, arg?: unknown) =>
    page.evaluate(([n, a]) => (window as any).__serverAlarm[n as string](a), [
      name,
      arg,
    ] as const);
  // A で ACK が断られ（別の人のログイン）、読み直しを止めたまま B（c2）へ替わる。
  await harness("switchUserQuietly", "boss");
  await harness("holdNextRead");
  await dialog(page).getByRole("button", { name: ACK_SHOWN }).click();
  await expect
    .poll(() => harness("acks").then((a: unknown[]) => a.length))
    .toBe(1);
  await harness("setConnection", "c2");
  await page.evaluate(
    (value) => (window as any).__serverAlarm.setSnapshot(value),
    snapshot(rows, "c2"),
  );
  await harness("releaseRead");
  await page.waitForTimeout(200);
  await expect(dialog(page)).not.toContainText(
    "ログインしている人が変わりました",
  );
});

for (const [label, enabled, allowed, stale] of [
  ["default", false, true, false],
  ["enabled", true, true, false],
  ["read only", true, false, false],
  ["mismatched definitions", true, true, true],
] as const) {
  test("buzzer ACK policy " + label, async ({ page }) => {
    await openServerList(
      page,
      [
        condition(PUMP, "active_unacked", "P-01 server", 1),
        condition(TEMP, "active_unacked", "other", 2),
      ],
      true,
      false,
      allowed,
      undefined,
      enabled,
      stale,
    );
    const list = dialog(page);
    await expect(list.locator("[data-alarm-buzzer]")).toContainText(
      "鳴っています",
    );
    await list.getByRole("button", { name: "ブザー停止", exact: true }).click();
    await expect
      .poll(() => page.evaluate(() => (window as any).__serverAlarm.silences()))
      .toBe(1);
    if (enabled && allowed && !stale) {
      await expect
        .poll(() =>
          page.evaluate(() => (window as any).__serverAlarm.ackGenerations()),
        )
        .toEqual(["viewer"]);
      const calls = await page.evaluate(() =>
        (window as any).__serverAlarm.acks(),
      );
      expect(calls[0].items.map((item: { id: string }) => item.id)).toEqual([
        PUMP,
      ]);
    } else {
      expect(
        await page.evaluate(() => (window as any).__serverAlarm.acks()),
      ).toEqual([]);
    }
    expect(
      await page.evaluate(() => (window as any).__serverAlarm.logins()),
    ).toEqual([]);
  });
}

test("automatic return removes only the restored alarm without an operator ACK", async ({
  page,
}) => {
  const automatic = {
    ...condition(PUMP, "active_unacked", "自動復旧ポンプ", 1),
    ackMode: "autoOnReturn",
  };
  const manual = condition(TEMP, "active_unacked", "手動確認温度", 2);
  await openServerList(page, [automatic, manual]);
  const rows = dialog(page).locator("[data-alarm-row]");
  await expect(rows).toHaveCount(2);
  const next = snapshot([
    {
      ...automatic,
      display: "normal",
      active: false,
      acked: true,
      occurrence: null,
      order_key: null,
      occurred_at_ms: null,
    },
    { ...manual, display: "returned_unacked", active: false },
  ]);
  next.mirror.seq++;
  next.buzzer = "quiet";
  await page.evaluate(
    (v) => (window as any).__serverAlarm.setSnapshot(v),
    next,
  );
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("手動確認温度");
  await expect(rows).toContainText("復帰・未確認");
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.acks()),
  ).toEqual([]);
});

test("buzzer ACK policy in the header keeps the personal alarm login", async ({
  page,
}) => {
  await openServerList(
    page,
    [condition(PUMP, "active_unacked", "連動ポンプ", 1)],
    true,
    false,
    true,
    undefined,
    true,
  );
  await page.getByRole("button", { name: "個人でログイン" }).click();
  const personal = page.getByRole("dialog", { name: "SCADA の確認者" });
  await personal.getByLabel("利用者名").fill("op");
  await personal.getByLabel("パスワード").fill("pw");
  await personal.getByRole("button", { name: "ログイン", exact: true }).click();
  await expect(dialog(page).locator("[data-alarm-session]")).toContainText(
    "op",
  );
  await page.evaluate(() =>
    (window as any).__serverAlarm.holdOtherAlarmWindow(),
  );
  await dialog(page)
    .getByRole("button", { name: "閉じる", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.evaluate(() => (window as any).__serverAlarm.holdNextRead());
  await page
    .locator('[data-operator-region="header"]')
    .getByRole("button", { name: "ブザー停止：ブザーを止める" })
    .click();
  await expect
    .poll(() =>
      page.evaluate(() => {
        const server = (window as any).__serverAlarm;
        return {
          held: server.readHeld(),
          stopped: server.silences(),
          acks: server.acks(),
        };
      }),
    )
    .toEqual({ held: true, stopped: 1, acks: [] });
  await page.evaluate(() => (window as any).__serverAlarm.releaseRead());
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__serverAlarm.ackGenerations()),
    )
    .toEqual([1]);
});

test("buzzer ACK policy in the header keeps the operator and the original occurrence", async ({
  page,
}) => {
  const pump = {
    ...condition(PUMP, "active_unacked", "連動ポンプ", 1),
    recurrence: 2,
  };
  await openServerList(
    page,
    [pump, condition(TEMP, "active_unacked", "手動確認温度", 2)],
    true,
    false,
    true,
    42,
    true,
  );
  const list = dialog(page);
  await expect(list.locator("[data-alarm-buzzer]")).toContainText(
    "鳴っています",
  );
  await list.getByRole("button", { name: "閉じる", exact: true }).click();
  await expect(list).toBeHidden();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page
    .locator('[data-operator-region="header"]')
    .getByRole("button", { name: "ブザー停止：ブザーを止める" })
    .click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__serverAlarm.ackGenerations()),
    )
    .toEqual([{ account: 42 }]);
  const requests = await page.evaluate(() =>
    (window as any).__serverAlarm.acks(),
  );
  expect(requests[0].items).toEqual([
    { id: PUMP, occurrence: pump.occurrence, recurrence: 2 },
  ]);
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.silences()),
  ).toBe(1);
  expect(
    await page.evaluate(() => (window as any).__serverAlarm.logins()),
  ).toEqual([]);
});

test("the operator view shows the applied translations in its language, and the history stays original (#607)", async ({
  page,
}) => {
  await serverFeedEntry(page);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project())),
  });
  const set = (texts: unknown) =>
    page.evaluate((next) => (window as any).__serverAlarm.setSnapshot(next), {
      ...snapshot([condition(PUMP, "active_unacked", "P-01 原文", 1)]),
      texts,
    });
  await set({ [PUMP]: { en: { name: "Pump 1", message: "Pump has failed" } } });
  await page.evaluate(
    (rows) => (window as any).__serverAlarm.setHistory(rows),
    [
      {
        seq: 1,
        event_id: "e1",
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 1, 0),
        kind: "occurred",
        alarm_id: PUMP,
        project_id: PROJECT,
        detail: {},
      },
      // 別の Project の行と、ログインの無い ACK・同じ名前の人の ACK。
      {
        seq: 2,
        event_id: "e2",
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 1, 1),
        kind: "occurred",
        alarm_id: PUMP,
        project_id: "other-project",
        detail: {},
      },
      ...[null, "u1"].map((id, i) => ({
        seq: 3 + i,
        event_id: "ack" + i,
        wall_time_ms: Date.UTC(2026, 11, 10, 0, 1, 2),
        kind: "acked",
        alarm_id: PUMP,
        actor: "閲覧者",
        actor_source: "scada",
        actor_scada_id: id,
        project_id: PROJECT,
        detail: {},
      })),
    ],
  );
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  // サンプルのヘッダーにある帯。
  const banner = page
    .getByRole("group", { name: /^(運転表示ヘッダー|Operator header)/ })
    .locator("[data-alarm-banner]");
  await expect(banner).toHaveAttribute("aria-label", /P-01 原文 の文/);
  const open = page.getByRole("button", {
    name: /^(アラーム一覧|Alarm list)$/,
  });

  await page.getByLabel("表示言語").selectOption("en");
  await expect(banner).toHaveAttribute("aria-label", /Pump 1 Pump has failed/);
  await expect(banner.locator("[data-alarm-banner-main]")).toHaveAttribute(
    "lang",
    "en",
  );
  await open.last().click();
  await expect(row(page, PUMP)).toContainText("Pump 1");
  await expect(row(page, PUMP).locator('td[lang="en"]')).toHaveText([
    "Pump 1",
    "Pump has failed",
  ]);
  // 選んだまま訳が変わっても、選択は警報の id で残る。
  const choose = row(page, PUMP).getByRole("checkbox");
  await choose.check();
  await set({ [PUMP]: { en: { name: "Feed pump" } } });
  await expect(row(page, PUMP)).toContainText("Feed pump");
  await expect(row(page, PUMP)).toContainText("P-01 原文 の文");
  await expect(choose).toBeChecked();
  // 選択欄は、操作の語と警報名の言語が別（語は窓の言語、名前は名前の欄の言語）。
  const chooseLangs = () =>
    choose.evaluate((box) =>
      box
        .getAttribute("aria-labelledby")!
        .split(" ")
        .map((id) => {
          const part = document.getElementById(id)!;
          return [
            part.textContent!.trim(),
            part.closest("[lang]")!.getAttribute("lang"),
          ];
        }),
    );
  await expect(choose).toHaveAccessibleName("Select Feed pump");
  expect(await chooseLangs()).toEqual([
    ["Select", "en"],
    ["Feed pump", "en"],
  ]);
  // 訳が使えなくなったら原文。
  await set(null);
  await expect(row(page, PUMP)).toContainText("P-01 原文");
  await expect(choose).toHaveAccessibleName("Select P-01 原文");
  expect(await chooseLangs()).toEqual([
    ["Select", "en"],
    ["P-01 原文", "ja"],
  ]);
  await set({ [PUMP]: { en: { name: "Feed pump" } } });

  // 固定の文は英語。警報サーバーへのログインの小窓と、断られた理由も。
  expect(await japaneseIn(dialog(page))).toEqual([]);
  await dialog(page)
    .getByRole("button", { name: /^ACK the \d+ shown$/ })
    .click();
  const signIn = page.getByRole("dialog", {
    name: "Sign in to the alarm server",
  });
  await signIn.getByLabel("User name").fill("op");
  await signIn.getByLabel("Password").fill("wrong");
  await signIn.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(signIn.getByRole("alert")).toHaveText(
    "The user name or the password is wrong.",
  );
  expect(await japaneseIn(signIn)).toEqual([]);
  await signIn.getByLabel("Password").fill("pw");
  await signIn.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(signIn).toHaveCount(0);
  await expect(dialog(page).locator("[data-alarm-session]")).toContainText(
    "Alarm server: signed in as op",
  );

  await dialog(page).getByRole("tab", { name: "History" }).click();
  await expect(dialog(page).locator("[data-history-original]")).toHaveText(
    "The alarm names in the history are shown in the original language.",
  );
  await expect(dialog(page).locator('[data-alarm-event="1"]')).toContainText(
    "P-01 原文",
  );
  await expect(
    dialog(page).locator('[data-alarm-event="1"]'),
  ).not.toContainText("pump");
  // 履歴の名前とメッセージは原文の言語、種類は英語。
  await expect(
    dialog(page).locator('[data-alarm-event="1"] td[lang="ja"]'),
  ).toHaveText(["P-01 原文", "P-01 原文 の文"]);
  await expect(dialog(page).locator('[data-alarm-event="1"]')).toContainText(
    "Occurred",
  );
  // 別の Project の原文の言語は分からない。
  const event = (seq: number) =>
    dialog(page).locator(`[data-alarm-event="${seq}"]`);
  await expect(event(2)).toContainText("another Project or unknown");
  await expect(event(2).locator('td[lang="ja"]')).toHaveCount(0);
  await expect(event(2).locator('td[lang=""]')).toHaveCount(2);
  // 「ログインなし」と訳すのは、照合元で見分けられるときだけ。
  await expect(event(3)).toContainText(
    "acknowledged by: not signed in (reported by SCADA, no personal ID)",
  );
  await expect(event(4)).toContainText(
    "acknowledged by: 閲覧者 (reported by SCADA, ID u1)",
  );
  await expect(event(4).locator('span[lang=""]')).toHaveText("閲覧者");
  expect(await japaneseIn(dialog(page))).toEqual([]);
});

/** 種別と表のある Project。保守の種別は、どの表にも載せていない。 */
function labelledProject() {
  const value = project() as any;
  value.manifest.schemaVersion = value.manifest.minRuntimeVersion = "0.38.0";
  value.alarms.classes = [
    { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
    { key: "process", name: "工程", severity: "low", ackMode: "none" },
    { key: "care", name: "保守", severity: "low", ackMode: "manual" },
  ];
  value.alarms.labelKeys = [{ key: "area", name: "エリア" }];
  value.alarms.tables = [
    {
      id: "0199f6ab-0000-7000-8000-00000000a001",
      name: "故障",
      classes: ["major"],
      view: "current",
    },
    {
      id: "0199f6ab-0000-7000-8000-00000000a002",
      name: "運転の記録",
      classes: ["process"],
      view: "events",
    },
  ];
  return value;
}
const labelled = (
  id: string,
  display: string,
  seq: number,
  labels: Record<string, string> | null,
) => ({ ...condition(id, display, id, seq), labels });
function labelledSnapshot(conditions: unknown[], seq = 40) {
  const value = snapshot(conditions);
  return { ...value, mirror: { ...value.mirror, history: { id: "h", seq } } };
}
const labelledEvent = (
  seq: number,
  kind: string,
  alarm: string | null,
  labels: Record<string, string> | null,
) => ({ ...historyEvent(seq, kind), alarm_id: alarm, labels });
const shownRows = (page: Page) =>
  dialog(page)
    .locator("[data-alarm-row]")
    .evaluateAll((rows) => rows.map((r) => r.getAttribute("data-alarm-row")));
const tabOf = (page: Page, name: string) =>
  dialog(page).getByRole("tab", { name, exact: true });
const hiddenUnacked = (page: Page) =>
  dialog(page).locator("[data-alarm-hidden-unacked]");

test("the tables split the current alarms, and the unacknowledged ones not shown are always counted", async ({
  page,
}) => {
  await openPreview(page, labelledProject());
  await setSnapshot(
    page,
    labelledSnapshot([
      labelled("m1", "active_unacked", 5, { class: "major", area: "A棟" }),
      labelled("m2", "active_unacked", 4, { class: "major", area: "B棟" }),
      labelled("c1", "active_unacked", 3, { class: "care", area: "A棟" }),
      labelled("n1", "active_unacked", 2, null),
      labelled("p1", "active_acked", 1, { class: "process" }),
    ]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page).getByRole("tab")).toHaveText([
    "現在（すべて）",
    "故障",
    "運転の記録",
    "履歴（すべて）",
  ]);
  expect(await shownRows(page)).toEqual(["m1", "m2", "c1", "n1", "p1"]);
  await expect(hiddenUnacked(page)).toHaveCount(0);
  await expect(
    row(page, "m1").locator('[data-alarm-label="class"]'),
  ).toHaveText("重故障");

  // 種別で絞ると、隠れた未確認の数が出る。見えている行だけを ACK する。
  const filter = dialog(page).locator(
    "#alarm-list-panel-current [data-label-filter=class] select",
  );
  await filter.selectOption({ label: "保守" });
  expect(await shownRows(page)).toEqual(["c1"]);
  await expect(hiddenUnacked(page)).toHaveAttribute(
    "data-alarm-hidden-unacked",
    "3",
  );
  await expect(
    dialog(page).getByRole("button", { name: "表示中の 1 件を ACK" }),
  ).toBeVisible();
  await filter.selectOption({ label: "なし" });
  expect(await shownRows(page)).toEqual(["n1"]);

  // 最初の表には、種別の無い警報と、どの表にも載せていない種別も出る。
  await tabOf(page, "故障").click();
  expect(await shownRows(page)).toEqual(["m1", "m2", "c1", "n1"]);
  await expect(hiddenUnacked(page)).toHaveCount(0);
  await dialog(page)
    .locator("#alarm-list-panel-current [data-label-filter=area] select")
    .selectOption({ label: "B棟" });
  expect(await shownRows(page)).toEqual(["m2"]);

  // 矢印キーは、表のタブを順にたどる。
  await tabOf(page, "故障").focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabOf(page, "運転の記録")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(hiddenUnacked(page)).toHaveAttribute(
    "data-alarm-hidden-unacked",
    "4",
  );
  await hiddenUnacked(page).click();
  await expect(tabOf(page, "現在（すべて）")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(await shownRows(page)).toHaveLength(5);

  // 絞り込みは、開き直すと解ける。
  await filter.selectOption({ label: "保守" });
  await dialog(page).getByRole("button", { name: "閉じる" }).first().click();
  await expect(dialog(page)).toHaveCount(0);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect.poll(() => shownRows(page)).toHaveLength(5);
});

/** 「故障」の表を出す一覧を置いた Project。 */
function tabledPart(size: { width: number; height: number }) {
  const value = labelledProject();
  value.screens
    .find((screen: { id: string }) => screen.id === START)
    .objects.push({
      id: "0199f6aa-0000-7000-8000-00000000e009",
      order: 995,
      x: 40,
      y: 40,
      ...size,
      rotation: 0,
      shape: {
        type: "eventList",
        source: "alarmCurrent",
        ack: true,
        table: value.alarms.tables[0].id,
        columns: ["state", "name"],
        style: { fontSize: 16 },
      },
    });
  return value;
}

test("a small list keeps the unacknowledged ones of the other tables in its few words", async ({
  page,
}) => {
  await openPreview(page, tabledPart({ width: 80, height: 40 }));
  const brief = page.locator("[data-event-list-brief]");
  const other = labelled("p1", "active_unacked", 4, { class: "process" });
  const own = labelled("m1", "active_unacked", 5, { class: "major" });
  const quiet = { ...own, display: "active_acked", acked: true };
  const inside = () =>
    page.locator("[data-event-list]").evaluate((frame) => {
      const box = frame.getBoundingClientRect();
      return [...frame.querySelectorAll("[data-event-list-brief] span")].every(
        (part) => {
          const { right, bottom } = part.getBoundingClientRect();
          return right <= box.right + 1 && bottom <= box.bottom + 1;
        },
      );
    });
  for (const [conditions, words] of [
    [
      [own, other],
      ["未確認あり", "ほかに未確認"],
    ],
    [
      [{ ...quiet, unavailable: "bad" }, other],
      ["ほかに未確認", "評価不能あり"],
    ],
    [[quiet, other], ["ほかに未確認"]],
    [[own], ["未確認あり"]],
  ] as const) {
    await setSnapshot(page, labelledSnapshot([...conditions]));
    await expect(brief.locator("span")).toHaveText([...words]);
    await expect(brief).toBeVisible();
    await expect.poll(inside).toBe(true);
  }
});

test("a list on the screen shows its table, counts the unacknowledged ones elsewhere, and is not split without the classes", async ({
  page,
}) => {
  await openPreview(page, tabledPart({ width: 720, height: 240 }));
  const conditions = [
    labelled("m1", "active_unacked", 5, { class: "major" }),
    labelled("p1", "active_unacked", 4, { class: "process" }),
    labelled("p2", "active_acked", 3, { class: "process" }),
    labelled("n1", "active_acked", 2, null),
  ];
  await setSnapshot(page, labelledSnapshot(conditions));
  const part = page.locator("[data-event-list]");
  const names = () =>
    part
      .locator("[data-alarm-row]")
      .evaluateAll((rows) => rows.map((r) => r.getAttribute("data-alarm-row")));
  // 最初の表なので、種別の無い警報も出る。
  await expect.poll(names).toEqual(["m1", "n1"]);
  await expect(part.locator("[data-event-list-title]")).toHaveText("故障");
  await expect(part.locator("[data-event-list-count]")).toHaveText(
    "警報 2 件（未確認 1 件）",
  );
  await expect(part.locator("[data-event-list-elsewhere]")).toHaveText(
    "ほかの表に未確認 1 件",
  );
  await expect(part.locator("[data-event-list-notice]")).toHaveCount(0);

  // 「一覧を開く」は同じ表のタブを開く。
  await part.getByRole("button", { name: "一覧を開く" }).click();
  await expect(tabOf(page, "故障")).toHaveAttribute("aria-selected", "true");
  expect(await shownRows(page)).toEqual(["m1", "n1"]);
  await page.keyboard.press("Escape");

  // 種別を持たない版へ戻ったら、0 件のうちから知らせ、隠さずに全部を出す。
  const unsplit = part.getByText("表に分けずにすべての警報を出しています");
  await setSnapshot(page, snapshot([]));
  await expect(unsplit).toBeVisible();
  await expect(part.locator("[data-event-list-count]")).toHaveText(
    "警報 0 件（未確認 0 件）",
  );
  await setSnapshot(page, snapshot(conditions));
  await expect.poll(names).toEqual(["m1", "p1", "p2", "n1"]);
  await expect(part.locator("[data-event-list-title]")).toHaveText(
    "警報の一覧",
  );
  await expect(part.locator("[data-event-list-elsewhere]")).toHaveCount(0);
  await expect(unsplit).toBeVisible();
  // 対応版へ戻れば、また表に分ける。
  await setSnapshot(page, labelledSnapshot(conditions));
  await expect.poll(names).toEqual(["m1", "n1"]);
  await expect(unsplit).toHaveCount(0);
});

test("the lists of the history read their own tables, and share the read of the same one", async ({
  page,
}) => {
  const value = labelledProject();
  const [faults, records] = value.alarms.tables;
  const empty = {
    ...records,
    id: "0199f6ab-0000-7000-8000-00000000a003",
    name: "空の表",
    classes: [],
  };
  value.alarms.tables.push(empty);
  const { objects } = value.screens.find(
    (screen: { id: string }) => screen.id === START,
  );
  [undefined, faults.id, records.id, records.id, empty.id].forEach(
    (table, index) =>
      objects.push({
        id: `0199f6aa-0000-7000-8000-00000000e01${index}`,
        order: 995 + index,
        x: 20 + 460 * (index % 2),
        y: 20 + 230 * Math.floor(index / 2),
        width: 440,
        height: 220,
        rotation: 0,
        shape: {
          type: "eventList",
          source: "alarmHistory",
          ...(table ? { table } : {}),
          columns: ["time", "kind", "name"],
          style: { fontSize: 14 },
        },
      }),
  );
  await openPreview(page, value);
  await setHistory(page, [
    labelledEvent(40, "occurred", "m1", { class: "major" }),
    labelledEvent(39, "definitionsApplied", null, null),
    labelledEvent(38, "occurred", "n1", null),
    labelledEvent(37, "occurred", "p1", { class: "process" }),
  ]);
  await setSnapshot(page, labelledSnapshot([]));
  const parts = page.locator("[data-event-list=alarmHistory]");
  const seqs = () =>
    parts.evaluateAll((lists) =>
      lists.map((list) =>
        [...list.querySelectorAll("[data-alarm-event]")].map((row) =>
          Number(row.getAttribute("data-alarm-event")),
        ),
      ),
    );
  // 最初の表には、種別の無い警報も出る。警報でない出来事は表に出ない。
  await expect.poll(seqs).toEqual([[40, 39, 38, 37], [40, 38], [37], [37], []]);
  await expect(parts.locator("[data-event-list-title]")).toHaveText([
    "警報の履歴",
    "故障",
    "運転の記録",
    "運転の記録",
    "空の表",
  ]);
  await expect(parts.nth(4)).toContainText("この表に載せる種別がありません");
  // 同じ表の 2 つは 1 回で読み、載せる種別の無い表は照会しない。どの表にも載せて
  // いない種別（保守）は、最初の表に入る。
  const calls = (await historyCalls(page)).filter(({ labels }) => labels);
  expect(calls.map((call) => [call.labels, call.label_missing])).toEqual([
    [{ class: ["major", "care"] }, ["class"]],
    [{ class: ["process"] }, undefined],
  ]);

  // 「一覧を開く」は、起きた順の表ならそのタブを、ほかは「履歴」を開く。
  for (const [index, tab] of [
    [2, "運転の記録"],
    [1, "履歴（すべて）"],
  ] as const) {
    await parts.nth(index).getByRole("button", { name: "一覧を開く" }).click();
    await expect(tabOf(page, tab)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("Escape");
  }

  // 種別を持たない版へ戻ったら、知らせて、隠さずに全部を出す。
  await setSnapshot(page, snapshot([]));
  await expect
    .poll(seqs, { timeout: 15_000 })
    .toEqual(Array(5).fill([40, 39, 38, 37]));
  await expect(
    parts.getByText("表に分けずにすべての警報を出しています"),
  ).toHaveCount(4);
});

test("a table of events asks for its classes, follows them, and leads to the unacknowledged alarm", async ({
  page,
}) => {
  const value = labelledProject();
  // 起きた順の表を最初にすると、種別の無い警報と載せ忘れた種別もそこに出る。
  value.alarms.tables.reverse();
  await openPreview(page, value);
  await setHistory(page, [
    labelledEvent(40, "occurred", "m1", { class: "major" }),
    labelledEvent(39, "definitionsApplied", null, null),
    labelledEvent(38, "occurred", "n1", null),
    labelledEvent(37, "occurred", "c1", { class: "care" }),
    labelledEvent(36, "occurred", "p1", { class: "process", area: "A棟" }),
  ]);
  await setSnapshot(
    page,
    labelledSnapshot([
      labelled("n1", "active_unacked", 2, null),
      labelled("p1", "active_acked", 1, { class: "process" }),
    ]),
  );
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await tabOf(page, "運転の記録").click();
  await expect.poll(() => shownSeqs(page)).toEqual([38, 37, 36]);
  const calls = await historyCalls(page);
  expect(calls).toHaveLength(1);
  expect(calls[0]).toMatchObject({
    labels: { class: ["process", "care"] },
    label_missing: ["class"],
    before: 41,
  });
  expect(calls[0].kind.split(",")).not.toContain("definitionsApplied");

  // 届いた出来事も、同じ条件で足す。
  await deliver(page, 1, [
    labelledEvent(41, "occurred", "m1", { class: "major" }),
    labelledEvent(42, "engineUnavailableStarted", null, null),
    labelledEvent(43, "returned", "p1", { class: "process" }),
  ]);
  await expect.poll(() => shownSeqs(page)).toEqual([43, 38, 37, 36]);
  await expect(
    dialog(page).locator("#alarm-list-panel-history").getByRole("checkbox"),
  ).toHaveCount(0);

  // 今も未確認の警報は「現在（すべて）」で開ける。
  const open = dialog(page).getByRole("button", {
    name: "現在（すべて）で開く",
  });
  await expect(open).toHaveCount(1);
  await open.click();
  await expect(tabOf(page, "現在（すべて）")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(row(page, "n1").getByRole("checkbox")).toBeFocused();

  // 履歴（すべて）は絞らず、区分を文字で探せる。
  await tabOf(page, "履歴（すべて）").click();
  await expect.poll(() => historyCalls(page)).toHaveLength(2);
  await expect.poll(() => shownSeqs(page)).toEqual([40, 39, 38, 37, 36]);
  const history = dialog(page).locator("#alarm-list-panel-history");
  await history.locator("[data-label-filter=area] input").fill("A棟");
  await history.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => shownSeqs(page)).toEqual([36]);
  expect((await historyCalls(page)).at(-1).labels).toEqual({ area: ["A棟"] });
});

test("the tables and the names of another Project are not used", async ({
  page,
}) => {
  await openPreview(page, labelledProject());
  const value = labelledSnapshot([
    labelled("m1", "active_unacked", 5, { class: "major", line: "1" }),
  ]);
  value.mirror.applied.project_id = "0199f6ab-0000-7000-8000-0000000000ff";
  await setSnapshot(page, value);
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await expect(dialog(page).getByRole("tab")).toHaveText(["現在", "履歴"]);
  await expect(
    row(page, "m1").locator('[data-alarm-label="class"]'),
  ).toHaveText("major");
  await expect(row(page, "m1").locator('[data-alarm-label="line"]')).toHaveText(
    "1",
  );
});

/** 区分だけを使い、表の無い Project で、履歴を A棟 に絞る。 */
async function openFilteredHistory(page: Page, hold = false) {
  const value = labelledProject();
  delete value.alarms.tables;
  await openPreview(page, value);
  await setHistory(
    page,
    Array.from({ length: 500 }, (_, i) =>
      labelledEvent(500 - i, "occurred", "m1", {
        class: "major",
        area: i % 2 ? "B棟" : "A棟",
      }),
    ),
  );
  const conditions = [
    labelled("m1", "active_unacked", 5, { class: "major", area: "A棟" }),
  ];
  await setSnapshot(page, labelledSnapshot(conditions, 500));
  await page.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  await tabOf(page, "履歴").click();
  await expect.poll(() => historyCalls(page)).toHaveLength(1);
  await expect.poll(async () => (await shownSeqs(page))[1]).toBe(499);
  await expect(hiddenUnacked(page)).toHaveCount(0);
  const history = dialog(page).locator("#alarm-list-panel-history");
  await history.locator("[data-label-filter=area] input").fill("A棟");
  if (hold)
    await page.evaluate(() => (window as any).__serverAlarm.holdHistory("any"));
  await history.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => historyCalls(page)).toHaveLength(2);
  expect((await historyCalls(page))[1].labels).toEqual({ area: ["A棟"] });
  return { history, conditions };
}

test("a filter whose field is gone after going back to an older server is dropped with its rows", async ({
  page,
}) => {
  const { history, conditions } = await openFilteredHistory(page);
  await expect.poll(async () => (await shownSeqs(page))[1]).toBe(498);
  // 表が無くても、絞っている間は隠れ得る未確認を知らせる。
  await expect(hiddenUnacked(page)).toHaveAttribute(
    "data-alarm-hidden-unacked",
    "1",
  );
  await expect(
    history.getByRole("button", { name: "現在で開く" }).first(),
  ).toBeVisible();

  // 値の候補だけが変わっても、取り直さない。
  await setSnapshot(
    page,
    labelledSnapshot(
      [labelled("m1", "active_unacked", 5, { class: "major", area: "C棟" })],
      500,
    ),
  );
  await expect(history.locator('datalist option[value="C棟"]')).toHaveCount(1);
  expect(await historyCalls(page)).toHaveLength(2);

  // 同じ接続のまま、履歴の位置の無い版へ戻る。
  await setSnapshot(page, snapshot(conditions));
  await expect(history.locator("[data-label-filter]")).toHaveCount(0);
  await expect.poll(() => historyCalls(page)).toHaveLength(3);
  await expect.poll(async () => (await shownSeqs(page))[1]).toBe(499);
  await expect(hiddenUnacked(page)).toHaveCount(0);
  const first = await shownSeqs(page);
  await history.getByRole("button", { name: "続きを読む" }).click();
  await expect
    .poll(async () => (await shownSeqs(page)).length)
    .toBeGreaterThan(first.length);
  const all = await shownSeqs(page);
  expect(all).toEqual(all.map((_, i) => 500 - i));
  await history.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(() => historyCalls(page)).toHaveLength(5);
  for (const call of (await historyCalls(page)).slice(2)) {
    expect(call.labels ?? {}).toEqual({});
    expect(call.label_missing ?? []).toEqual([]);
  }
});

test("an answer to a filter that is gone meanwhile is not shown", async ({
  page,
}) => {
  const { history, conditions } = await openFilteredHistory(page, true);
  await setSnapshot(page, snapshot(conditions));
  await expect(history.locator("[data-label-filter]")).toHaveCount(0);
  await page.evaluate(() => (window as any).__serverAlarm.releaseHistory());
  await expect.poll(() => historyCalls(page)).toHaveLength(3);
  await expect
    .poll(async () => (await shownSeqs(page)).slice(0, 2))
    .toEqual([500, 499]);
  expect((await historyCalls(page))[2].labels ?? {}).toEqual({});
});

test("the tables and the fields are named in the operating language, and the values stay original", async ({
  page,
}) => {
  const value = labelledProject();
  value.localization = { defaultLocale: "ja", locales: ["ja", "en"] };
  value.alarms.classes[0].nameTranslations = { en: "Major fault" };
  value.alarms.labelKeys[0].nameTranslations = { en: "Area" };
  value.alarms.tables[0].nameTranslations = { en: "Faults" };
  value.alarms.tables[1].nameTranslations = { en: "Operation log" };
  await openPreview(page, value);
  await setHistory(
    page,
    Array.from({ length: 150 }, (_, i) =>
      labelledEvent(150 - i, "occurred", "p1", {
        class: "process",
        area: "旧工場",
      }),
    ),
  );
  await setSnapshot(
    page,
    labelledSnapshot(
      [
        labelled("m1", "active_unacked", 5, { class: "major", area: "A棟" }),
        labelled("c1", "active_unacked", 3, { class: "care" }),
      ],
      150,
    ),
  );
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語").selectOption("en");
  await page
    .getByRole("button", { name: /^(アラーム一覧|Alarm list)$/ })
    .last()
    .click();
  await expect(dialog(page).getByRole("tab")).toHaveText([
    "Current (all)",
    "Faults",
    "Operation log",
    "History (all)",
  ]);
  await expect(tabOf(page, "Faults")).toHaveAttribute("lang", "en");
  const cell = (id: string, key: string) =>
    row(page, id).locator(`[data-alarm-label="${key}"]`);
  await expect(cell("m1", "class")).toHaveText("Major fault");
  await expect(cell("m1", "class")).toHaveAttribute("lang", "en");
  // 訳の無い名前と、区分の値は原文のまま。
  await expect(cell("c1", "class")).toHaveText("保守");
  await expect(cell("c1", "class")).toHaveAttribute("lang", "ja");
  await expect(cell("m1", "area")).toHaveText("A棟");
  await expect(cell("m1", "area")).toHaveAttribute("lang", "ja");
  await expect(
    dialog(page).locator("#alarm-list-panel-current [data-label-filter=area]"),
  ).toContainText("Area");
  expect(await japaneseIn(dialog(page))).toEqual([]);

  await tabOf(page, "Operation log").click();
  await expect.poll(async () => (await shownSeqs(page)).length).toBe(100);
  await expect(hiddenUnacked(page)).toHaveText(
    "2 unacknowledged alarms are not shown here. Show all",
  );
  expect(await japaneseIn(dialog(page))).toEqual([]);
  // 今の定義に無い過去の値は、見出しが訳でも原文の言語。
  const past = dialog(page).locator(
    '[data-alarm-event="150"] [data-alarm-label="area"]',
  );
  await expect(past).toHaveText("旧工場");
  await expect(past).toHaveAttribute("lang", "ja");
  expect(await historyCalls(page)).toHaveLength(1);
});

// 開いたまま言語が替わるのは運転専用の画面。編集側の窓は言語を開くときに決めるので、
// 窓を直接載せて、画面の言語を替える。
test("a language change while the history is shown renames the tabs and columns, and keeps the rows", async ({
  page,
}) => {
  const value = labelledProject();
  value.alarms.labelKeys[0].nameTranslations = { en: "Area" };
  value.alarms.tables[1].nameTranslations = { en: "Operation log" };
  await page.goto("/");
  await page.evaluate(
    async ({ alarms, projectId }) => {
      const load = (path: string) => import(/* @vite-ignore */ path);
      const { mount } = await load("/@id/svelte");
      const { appLanguage } = await load("/src/lib/localization.svelte.ts");
      const list = await load("/src/lib/alarm-list/AlarmListWindow.svelte");
      const asked: unknown[] = [];
      Object.assign(window, {
        __asked: asked,
        __speak: (locale: string) => (appLanguage.locale = locale),
      });
      appLanguage.locale = "en";
      const nothing = () => {};
      mount(list.default, {
        target: document.body,
        props: {
          open: true,
          get locale() {
            return appLanguage.locale;
          },
          originalLocale: "ja",
          snapshot: {
            monitored: { projectId },
            applied: {
              projectId,
              projectRevision: 1,
              appliedAtMs: 0,
              displays: {},
            },
            engine: {
              session: { id: "s", generation: 1 },
              seq: 1,
              unavailable: null,
              conditions: {},
            },
            status: "running",
            pendingConditionChanges: false,
            pendingDisplayChanges: false,
            pendingUnknown: false,
            historyWriteFailure: null,
            rereadFailure: null,
            server: { current: true, history: { id: "h", seq: 150 } },
          },
          feed: {
            history: async (query: { beforeSeq: number | null }) => {
              asked.push(query);
              const last = Math.min(150, (query.beforeSeq ?? 151) - 1);
              return Array.from({ length: Math.min(100, last) }, (_, i) => ({
                seq: last - i,
                historyId: "h",
                sessionId: "",
                event: {
                  atMs: 1000 + last - i,
                  conditionId: "p1",
                  kind: "occurred",
                  detail: {},
                },
                display: null,
                projectId,
                labels: { class: "process", area: "旧工場" },
              }));
            },
          },
          snapshotCurrent: true,
          viewer: "a",
          synced: true,
          historyTail: {
            id: "h",
            generation: 1,
            from: 150,
            seq: 150,
            events: [],
          },
          projectId,
          projectRevision: 1,
          alarms,
          onclose: nothing,
          onrefresh: nothing,
          onstopbuzzer: async () => null,
        },
      });
    },
    { alarms: value.alarms, projectId: PROJECT },
  );
  const asked = () => page.evaluate(() => (window as any).__asked.length);
  const heading = dialog(page)
    .locator("#alarm-list-panel-history th[scope=col]")
    .last();
  await tabOf(page, "Operation log").click();
  await expect.poll(async () => (await shownSeqs(page)).length).toBe(100);
  await dialog(page).getByRole("button", { name: "Read more" }).click();
  await expect.poll(async () => (await shownSeqs(page)).length).toBe(150);
  await expect(heading).toHaveText("Area");
  expect(await asked()).toBe(2);

  await page.evaluate(() => (window as any).__speak("ja"));
  await expect(tabOf(page, "運転の記録")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(heading).toHaveText("エリア");
  expect(await shownSeqs(page)).toHaveLength(150);
  expect(await asked()).toBe(2);
});
