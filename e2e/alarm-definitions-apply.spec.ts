import { savedProject } from "./helpers/project-files";
import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { openAlarmDefinitions } from "./helpers/designer";

// 定義の作業タブの「警報サーバー」の節（#480 P6b-4b、警報サーバー接続の設計 §4）。
// 端末の host の代わりに、テスト用のエントリーで Project のファイルの口と
// `server_alarm_*`・`server_alarm_definitions_*` の invoke を偽物にする。

const PROJECT = sample.manifest.projectId;
const TEMP = sample.alarms.definitions[0];
const PUMP = sample.alarms.definitions[1];

async function applyEntry(page: Page) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);/;
    expect(original).toMatch(mount);
    const injected = `
      const { serverAlarmFeed, alarmSourceWatch } = await import("/src/lib/server-alarm-feed.ts");
      const { alarmDefinitionsApplyPort } = await import("/src/lib/alarm-definitions-apply.ts");
      const project = ${JSON.stringify(JSON.stringify(savedProject(sample)))};
      const pump = ${JSON.stringify(PUMP)};
      const { writable, fromStore } = await import("/@id/svelte/store");
      const viewer = writable("a");
      const viewing = fromStore(viewer);
      window.__login = (name) => viewer.set(name);
      const handlers = new Map();
      const state = {
        source: "alarmServer",
        connection: "c",
        hub: "hub-1",
        // 同じ Project の古い版（名前だけ違う）が適用済み。
        applied: { projectId: ${JSON.stringify(PROJECT)}, revision: 2, hash: "h-old",
                   etag: '"e-2"', appliedAtMs: Date.UTC(2026, 11, 10), appliedBy: "op",
                   applyGeneration: 1, definitions: [{ ...pump, name: "古い名前" }] },
        statusReads: 0,
        applies: [],
        takeovers: [],
        logins: [],
        session: null,
        generation: 0,
        applyError: null,
        // 保存した Project の訳と、適用済みの訳（#607 L5b）。
        texts: { hash: "t-none", count: 0 },
        appliedTexts: null,
        translationApplies: [],
        translationsError: null,
        holdApply: false,
        releaseApply: null,
        viewers: new Set(),
        nextViewer: 0,
      };
      const fire = (name, payload) => {
        for (const handler of handlers.get(name) ?? []) handler({ payload });
      };
      const getState = () => state.applied
        ? { kind: "applied", ...state.applied }
        : { kind: "not_applied" };
      const status = () => {
        const comparison = !state.applied ? "notApplied"
          : state.applied.projectId !== ${JSON.stringify(PROJECT)} ? "otherProject"
          : state.applied.hash === "h-new" ? "same" : "differs";
        return {
          definitions: { connectionId: state.connection, hubId: state.hub, state: getState() },
          sending: { projectId: ${JSON.stringify(PROJECT)}, definitions: [pump], indexes: [1], hash: "h-new" },
          refusal: null,
          excluded: [{ index: 0, id: ${JSON.stringify(TEMP.id)}, name: ${JSON.stringify(TEMP.name)} }],
          comparison,
          revision: comparison === "differs" ? state.applied.revision + 1
            : comparison === "notApplied" ? 1 : null,
          translations: {
            comparison: comparison !== "same" ? "withDefinitions"
              : (state.appliedTexts?.hash ?? "t-none") === state.texts.hash ? "same" : "differs",
            basis: state.appliedTexts?.id ?? null,
            textsHash: state.texts.hash,
            count: state.texts.count,
            showing: comparison === "same" && !!state.appliedTexts,
          },
        };
      };
      const applyTexts = (args) => {
        if (state.translationsError) {
          const error = state.translationsError;
          state.translationsError = null;
          return { status: "failed", error };
        }
        if (args.basis !== (state.appliedTexts?.id ?? null))
          return { status: "failed", error: { code: "alarm_translations_changed", message: "x" } };
        if ((state.appliedTexts?.hash ?? "t-none") === args.textsHash) return { status: "unchanged" };
        state.appliedTexts = { id: "id-" + args.textsHash, hash: args.textsHash };
        return { status: "applied" };
      };
      const sendApply = async (args, takeover) => {
        (takeover ? state.takeovers : state.applies).push(args);
        if (!state.session || args.generation !== state.session.generation)
          throw { code: "alarm_session_changed", message: "x" };
        if (args.connectionId !== state.connection)
          throw { code: "alarm_connection_changed", message: "x" };
        if (state.noAnswer !== undefined) {
          // 応答が無く、host の読み直しが送った先の版と違った（または読めなかった）。
          const definitions = state.noAnswer;
          state.noAnswer = undefined;
          return { status: "notAppliedWithoutAnswer", definitions };
        }
        if (state.applyError) {
          const error = state.applyError;
          state.applyError = null;
          if (state.holdApply) {
            state.holdApply = false;
            return new Promise((_, reject) => { state.releaseApply = () => reject(error); });
          }
          throw error;
        }
        const revision = takeover || !state.applied ? 1 : state.applied.revision + 1;
        state.applied = { projectId: args.projectId, revision, hash: args.hash, etag: '"e-n"',
                          appliedAtMs: Date.UTC(2026, 11, 11), appliedBy: state.session.username,
                          applyGeneration: 2, definitions: [pump] };
        const answer = { status: "applied", translations: applyTexts(args), answer: {
          connectionId: args.connectionId, hubId: args.hubId, etag: '"e-n"', unchanged: false,
          applied: { projectId: args.projectId, revision, hash: args.hash, appliedAtMs: 0,
                     appliedBy: state.session.username, applyGeneration: 2 },
          added: [], changed: [pump.id], removed: [], displayChanged: [], ended: [] } };
        if (state.holdApply) {
          state.holdApply = false;
          return new Promise((resolve) => { state.releaseApply = () => resolve(answer); });
        }
        return answer;
      };
      const invoke = async (command, args) => {
        if (command === "server_alarm_source") return state.source;
        if (command === "server_alarm_snapshot")
          return { source: state.source, status: null, connected: false, current: false,
                   awaiting: "connecting", error: null, mirror: null, buzzer: "quiet",
                   buzzerSound: null };
        if (command === "server_alarm_definitions_status") {
          state.statusReads += 1;
          if (args.fileId !== 7 && args.fileId !== 8) throw new Error("unknown file");
          return status();
        }
        if (command === "server_alarm_definitions_apply") return sendApply(args, false);
        if (command === "server_alarm_definitions_takeover") return sendApply(args, true);
        if (command === "server_alarm_translations_apply") {
          state.translationApplies.push(args);
          const outcome = applyTexts(args);
          if (outcome.status === "failed") throw outcome.error;
          return outcome;
        }
        if (command === "server_alarm_session") return state.session;
        if (command === "server_alarm_login") {
          if (args.connectionId !== state.connection)
            throw { code: "alarm_connection_changed", message: "x" };
          state.logins.push({ username: args.username, need: args.need });
          if (args.password !== "pw") throw { code: "alarm_login_failed", message: "x" };
          state.session = { username: args.username, canAck: false, canDefine: true,
                            connectionId: state.connection, generation: ++state.generation };
          fire("server_alarm_session", state.session);
          return state.session;
        }
        if (command === "server_alarm_logout") {
          state.session = null;
          fire("server_alarm_session", null);
          return null;
        }
        if (command === "server_alarm_session_watch") {
          state.viewers.add(++state.nextViewer);
          return state.nextViewer;
        }
        if (command === "server_alarm_session_unwatch") {
          state.viewers.delete(args.handle);
          return null;
        }
        throw new Error("unexpected " + command);
      };
      const listen = async (name, handler) => {
        const set = handlers.get(name) ?? new Set();
        set.add(handler);
        handlers.set(name, set);
        return () => set.delete(handler);
      };
      const projectFileService = {
        async open() {
          return { fileId: 7, file: new File([project], "process.json", { type: "application/json" }) };
        },
        // 「名前を付けて保存」は別のファイル（8）になる。
        async save(request) {
          return request.saveAs
            ? { fileId: 8, fileName: "process-copy.json" }
            : { fileId: 7, fileName: "process.json" };
        },
        serverAlarmFeed: serverAlarmFeed(invoke, listen, undefined),
        alarmSource: alarmSourceWatch(invoke, listen),
        alarmDefinitions: alarmDefinitionsApplyPort(invoke),
      };
      window.__alarmApply = {
        state,
        setSource(source) { state.source = source; fire("server_alarm_source", source); },
        release() { state.releaseApply?.(); },
      };
      mount(App, {target: document.getElementById("app"), props: { projectFileService, get viewerKey() {return viewing.current;} }});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

const section = (page: Page) =>
  page.getByRole("region", { name: "警報サーバー", exact: true });
const applyButton = (page: Page) =>
  section(page).getByRole("button", {
    name: "警報サーバーへ適用",
    exact: true,
  });
const loginDialog = (page: Page) =>
  page.getByRole("dialog", { name: "警報サーバーへのログイン", exact: true });
const confirmDialog = (page: Page) =>
  page.getByRole("dialog", {
    name: /警報サーバーへ適用しますか|引き継ぎますか/,
  });
const mock = <T>(page: Page, read: string): Promise<T> =>
  page.evaluate(`window.__alarmApply.${read}`) as Promise<T>;

async function open(page: Page) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await applyEntry(page);
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.keyboard.press("Control+o");
  await expect(page.getByTestId("project-status")).toHaveText(
    "Project を読み込みました。",
  );
  await openAlarmDefinitions(page);
  await expect(section(page)).toBeVisible();
}

async function login(page: Page, password = "pw") {
  await expect(loginDialog(page)).toBeVisible();
  await loginDialog(page).getByLabel("利用者名").fill("eng");
  await loginDialog(page).getByLabel("パスワード").fill(password);
  await loginDialog(page).getByRole("button", { name: "ログイン" }).click();
}

test("the section compares the saved Project, and applies once after login and a second press", async ({
  page,
}) => {
  await open(page);
  await expect(section(page).locator("[data-alarm-apply-hub]")).toHaveText(
    "hub-1",
  );
  await expect(
    section(page).locator("[data-alarm-apply-comparison]"),
  ).toHaveText("違う（未適用の変更あり）");
  await expect(
    section(page).locator("[data-alarm-apply-applied]"),
  ).toContainText("revision 2");
  // 上下限の定義は送らない。
  await expect(
    section(page).locator("[data-alarm-apply-excluded]"),
  ).toContainText("警報サーバー未対応のため適用しません");
  await expect(
    section(page).locator("[data-alarm-apply-excluded]"),
  ).toContainText(TEMP.name);

  // ログインの小窓を出し、ログインの後も送らない。
  await applyButton(page).click();
  await login(page);
  await expect(loginDialog(page)).toHaveCount(0);
  expect(await mock(page, "state.logins")).toEqual([
    { username: "eng", need: "define" },
  ]);
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);
  await expect(section(page).locator("[data-alarm-session]")).toContainText(
    "警報サーバー: ログイン中 eng",
  );

  // もう一度押すと差分の確認の後に 1 回だけ送る。
  await applyButton(page).click();
  await expect(confirmDialog(page)).toContainText("追加 0・変更 1・削除 0");
  await expect(confirmDialog(page)).toContainText("回は終わります");
  await expect(confirmDialog(page)).toContainText(TEMP.name);
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(section(page).locator("[data-alarm-apply-message]")).toHaveText(
    "revision 3 を適用しました（追加 0・変更 1・削除 0・終えた回 0）。",
  );
  const applies = await mock<Record<string, unknown>[]>(page, "state.applies");
  expect(applies).toHaveLength(1);
  expect(applies[0]).toMatchObject({
    fileId: 7,
    connectionId: "c",
    hubId: "hub-1",
    applied: { etag: '"e-2"', projectId: PROJECT, revision: 2, hash: "h-old" },
    projectId: PROJECT,
    hash: "h-new",
    generation: 1,
  });
  // 結果の後に読み直す。
  await expect(
    section(page).locator("[data-alarm-apply-comparison]"),
  ).toHaveText("同じ");
  await expect(applyButton(page)).toBeDisabled();

  // ログアウトは節から。
  await section(page).getByRole("button", { name: "ログアウト" }).click();
  await expect(section(page).locator("[data-alarm-session]")).toHaveCount(0);
});

test("412 says it was applied elsewhere and reads again; invalid definitions mark the Project row", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.applyError = {
      code: "alarm_rejected",
      upstream: { status: 412, body: { kind: "precondition_failed" } },
    };
  });
  const reads = await mock<number>(page, "state.statusReads");
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(
    section(page).locator("[data-alarm-apply-message]"),
  ).toContainText("ほかで適用されました");
  await expect
    .poll(() => mock<number>(page, "state.statusReads"))
    .toBeGreaterThan(reads);
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(1);

  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.applyError = {
      code: "alarm_rejected",
      upstream: {
        status: 400,
        body: {
          kind: "invalid_definitions",
          problems: [
            {
              index: 0,
              field: "name",
              code: "too_long",
              message: "長すぎます",
            },
          ],
        },
      },
    };
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(
    section(page).locator("[data-alarm-apply-message]"),
  ).toContainText("印の付いた行");
  // 送った列の 0 番は Project の 1 行目（PUMP）。
  const table = page.getByRole("table", { name: "警報の定義", exact: true });
  await expect(table.locator(`tr[data-alarm-id="${PUMP.id}"]`)).toHaveAttribute(
    "data-alarm-problem",
    "",
  );
  await expect(table.locator(`tr[data-alarm-id="${PUMP.id}"]`)).toContainText(
    "name: 長すぎます",
  );
  await expect(
    table.locator(`tr[data-alarm-id="${TEMP.id}"]`),
  ).not.toHaveAttribute("data-alarm-problem", "");
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(2);
});

test("another Project's version is taken over after a confirm that says its occurrences end", async ({
  page,
}) => {
  await open(page);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.applied.projectId = "other-project";
  });
  await section(page).getByRole("button", { name: "読み直す" }).click();
  await expect(
    section(page).locator("[data-alarm-apply-comparison]"),
  ).toHaveText("別の Project");
  const takeover = section(page).getByRole("button", {
    name: "別の Project から引き継いで適用",
  });
  await takeover.click();
  await login(page);
  await takeover.click();
  await expect(confirmDialog(page)).toContainText("other-project");
  await expect(confirmDialog(page)).toContainText("今の回はすべて終わります");
  await confirmDialog(page)
    .getByRole("button", { name: "引き継いで適用", exact: true })
    .click();
  await expect(section(page).locator("[data-alarm-apply-message]")).toHaveText(
    "revision 1 を適用しました（追加 0・変更 1・削除 0・終えた回 0）。",
  );
  expect(await mock<unknown[]>(page, "state.takeovers")).toHaveLength(1);
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);
});

test("switching the account closes the login dialog and drops what was typed", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await loginDialog(page).getByLabel("利用者名").fill("eng");
  await loginDialog(page).getByLabel("パスワード").fill("pw");
  await page.evaluate(() => (window as any).__login("b"));
  await expect(loginDialog(page)).toHaveCount(0);
  await applyButton(page).click();
  await expect(loginDialog(page).getByLabel("利用者名")).toHaveValue("");
  await expect(loginDialog(page).getByLabel("パスワード")).toHaveValue("");
  expect(await mock<unknown[]>(page, "state.logins")).toHaveLength(0);
});

test("a connection change closes the login dialog and discards an apply answer", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await expect(loginDialog(page)).toBeVisible();
  // 小窓を開いた後に接続が変わった: パスワードを送らずに閉じて読み直す。
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.connection = "c2";
  });
  await login(page);
  await expect(loginDialog(page)).toHaveCount(0);
  await expect(
    section(page).locator("[data-alarm-apply-message]"),
  ).toContainText("接続が変わりました");
  expect(await mock<unknown[]>(page, "state.logins")).toHaveLength(0);

  // 新しい接続でログインして送り、応答を待つ間に接続が変わったら結果を出さない。
  await applyButton(page).click();
  await login(page);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.holdApply = true;
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect
    .poll(() => mock<unknown[]>(page, "state.applies").then((a) => a.length))
    .toBe(1);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.connection = "c3";
  });
  // 保存で読み直し、表示の接続が替わる。
  const reads = await mock<number>(page, "state.statusReads");
  await page.keyboard.press("Control+s");
  await expect
    .poll(() => mock<number>(page, "state.statusReads"))
    .toBeGreaterThan(reads);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { release(): void } };
    w.__alarmApply.release();
  });
  // 結果の後の読み直しが終わっても、古い接続への答えは出さない。
  await expect
    .poll(() => mock<number>(page, "state.statusReads"))
    .toBeGreaterThan(reads + 1);
  await expect(
    section(page).locator("[data-alarm-apply-comparison]"),
  ).toHaveText("同じ");
  await expect(section(page).locator("[data-alarm-apply-message]")).toHaveCount(
    0,
  );
});

test("a connection change closes an open definition confirmation and requires login to the new server", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  await applyButton(page).click();
  await expect(confirmDialog(page)).toBeVisible();

  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.connection = "c2";
    w.__alarmApply.state.applied = null;
  });
  await page.keyboard.press("Control+s");
  await expect(confirmDialog(page)).toBeHidden();
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);

  await applyButton(page).click();
  await login(page);
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(
    section(page).locator("[data-alarm-apply-message]"),
  ).toContainText("revision 1 を適用しました");
  expect(await mock<unknown[]>(page, "state.applies")).toEqual([
    expect.objectContaining({ connectionId: "c2" }),
  ]);
});

test("the provisional alarm source refuses and guides to the source switch", async ({
  page,
}) => {
  await open(page);
  await page.evaluate(() => {
    const w = window as unknown as {
      __alarmApply: { setSource(s: string): void };
    };
    w.__alarmApply.setSource("provisional");
  });
  await expect(
    section(page).locator("[data-alarm-apply-provisional]"),
  ).toContainText("警報の元を「警報サーバー」へ切り替えて");
  await expect(applyButton(page)).toBeDisabled();
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);
});

test("a Save As while the confirm is open sends nothing for the previous file (#550)", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  await applyButton(page).click();
  await expect(confirmDialog(page)).toBeVisible();
  // 確認を開いたまま別のファイルへ保存した。
  await page.keyboard.press("Control+Shift+S");
  await expect(page.getByTestId("project-status")).toContainText("保存");
  await expect(confirmDialog(page)).toBeHidden();
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(0);
});

test("a server's problem marks the same definition after an unsaved row deletion (#550)", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  const table = page.getByRole("table", { name: "警報の定義", exact: true });
  // 保存していない編集で 1 行目（上下限の TEMP）を消す。送るのは保存済みの Project の
  // まま（送った列の 0 番は保存済みの 2 行目の PUMP、編集中の表では 1 行目）。
  await table
    .getByRole("button", { name: `${TEMP.name} を選ぶ`, exact: true })
    .click();
  await page.getByRole("button", { name: "警報を削除", exact: true }).click();
  await expect(table.locator(`tr[data-alarm-id="${TEMP.id}"]`)).toHaveCount(0);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.applyError = {
      code: "alarm_rejected",
      upstream: {
        status: 400,
        body: {
          kind: "invalid_definitions",
          problems: [
            {
              index: 0,
              field: "name",
              code: "too_long",
              message: "長すぎます",
            },
          ],
        },
      },
    };
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(
    section(page).locator("[data-alarm-apply-message]"),
  ).toContainText("印の付いた行");
  // 行の番号ではなく定義の id で、PUMP に印が付く。
  await expect(table.locator(`tr[data-alarm-id="${PUMP.id}"]`)).toHaveAttribute(
    "data-alarm-problem",
    "",
  );
});

test("an unanswered apply whose re-read is not of the target is 'result unknown', not 'not applied' (#550)", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  const message = section(page).locator("[data-alarm-apply-message]");
  // 読み直せなかった。
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.noAnswer = null;
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message).toContainText("結果不明");
  await expect(message).not.toContainText("未適用です");
  // 読み直しは別の Hub の版だった。
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.noAnswer = {
      connectionId: w.__alarmApply.state.connection,
      hubId: "hub-other",
      state: { kind: "not_applied" },
    };
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message).toContainText("結果不明");
  await expect(message).not.toContainText("未適用です");
});

test("a rejection answered after the same file was saved again marks no row (#550)", async ({
  page,
}) => {
  await open(page);
  await applyButton(page).click();
  await login(page);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.holdApply = true;
    w.__alarmApply.state.applyError = {
      code: "alarm_rejected",
      upstream: {
        status: 400,
        body: {
          kind: "invalid_definitions",
          problems: [
            {
              index: 0,
              field: "name",
              code: "too_long",
              message: "長すぎます",
            },
          ],
        },
      },
    };
  });
  await applyButton(page).click();
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect
    .poll(() => mock<unknown[]>(page, "state.applies").then((a) => a.length))
    .toBe(1);
  // 答えを待つ間に同じファイルへ保存し直した。
  await page.keyboard.press("Control+s");
  await expect(page.getByTestId("project-status")).toContainText("保存");
  await page.evaluate(() =>
    (
      window as unknown as { __alarmApply: { release(): void } }
    ).__alarmApply.release(),
  );
  const message = section(page).locator("[data-alarm-apply-message]");
  await expect(message).toContainText("行の印は付けません");
  const table = page.getByRole("table", { name: "警報の定義", exact: true });
  await expect(
    table.locator(`tr[data-alarm-id="${PUMP.id}"]`),
  ).not.toHaveAttribute("data-alarm-problem", "");
});

/** 保存した Project の訳を変え、読み直す。 */
async function setTexts(page: Page, hash: string, count: number) {
  await page.evaluate(
    ([hash, count]) => {
      const w = window as unknown as { __alarmApply: { state: any } };
      w.__alarmApply.state.texts = { hash, count };
    },
    [hash, count] as const,
  );
  await section(page).getByRole("button", { name: "読み直す" }).click();
}

test("the translations go with the definitions, and alone once those are applied (#607)", async ({
  page,
}) => {
  await open(page);
  await setTexts(page, "t-1", 1);
  const translations = section(page).locator("[data-alarm-translations]");
  const translate = section(page).getByRole("button", {
    name: "翻訳を適用",
    exact: true,
  });
  const translateDialog = page.getByRole("dialog", {
    name: "翻訳を適用しますか",
  });
  const message = section(page).locator("[data-alarm-apply-message]");
  await expect(translations).toContainText("定義の適用と一緒に適用します");
  await expect(translate).toHaveCount(0);

  // 定義と一緒の適用で、訳だけ失敗する。
  await applyButton(page).click();
  await login(page);
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.translationsError = { code: "storage_failed" };
  });
  await applyButton(page).click();
  await expect(confirmDialog(page)).toContainText("翻訳も一緒に適用します");
  await confirmDialog(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message).toContainText("revision 3 を適用しました");
  await expect(message).toContainText("翻訳は適用できていません");
  await expect(message).toContainText("警報は原文で表示します。");
  await expect(applyButton(page)).toBeDisabled();
  await expect(translations).toContainText("翻訳の変更あり");

  // 訳だけをやり直す。定義は送らない。
  await translate.click();
  await expect(translateDialog).toContainText("ACK は変わりません");
  await translateDialog
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message).toContainText("翻訳を適用しました");
  await expect(translations).toContainText("適用済みと同じ（1 件）");
  await expect(translate).toHaveCount(0);
  expect(await mock<unknown[]>(page, "state.applies")).toHaveLength(1);
  expect(await mock<unknown[]>(page, "state.translationApplies")).toEqual([
    expect.objectContaining({
      fileId: 7,
      connectionId: "c",
      hubId: "hub-1",
      revision: 3,
      hash: "h-new",
      textsHash: "t-1",
      basis: null,
      generation: 1,
    }),
  ]);

  // 確認を開いた後に別の窓が適用した: 上書きせず、いまの表示を添える。
  await setTexts(page, "t-2", 1);
  await translate.click();
  await page.evaluate(() => {
    const w = window as unknown as { __alarmApply: { state: any } };
    w.__alarmApply.state.appliedTexts = { id: "id-other", hash: "t-other" };
  });
  await translateDialog
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message).toContainText("ほかで翻訳が適用されました");
  await expect(message).toContainText("適用済みの別の翻訳で表示します");
  await expect(translate).toBeEnabled();
});
