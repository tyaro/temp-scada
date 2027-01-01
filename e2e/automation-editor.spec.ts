import { readFile } from "node:fs/promises";
import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { chooseMenuItem, chooseTheme } from "./helpers/designer";

// 作業タブ「自動の処理」（S10b A3-3、server-automation 設計 §4.2・§5）。端末の host の
// 代わりに、Project のファイルの口と `server_automations*` の invoke を偽物にする。

const PROJECT = sample.manifest.projectId;
const ID = "0199f6a1-0000-7000-8000-0000000000a1";
const REQUEST = {
  id: ID,
  name: "受付",
  enabled: true,
  trigger: { kind: "risingEdge", tag: "PLC.REQ" },
  handshake: { done: "PLC.DONE", requestOffTimeoutMs: 10000 },
  action: { kind: "write", target: "PLC.OUT", value: { constant: true } },
};

async function entry(page: Page, automations: unknown[]) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);/;
    expect(original).toMatch(mount);
    const project = JSON.stringify({
      ...sample,
      ...(automations.length ? { automations } : {}),
    });
    const injected = `
      const { automationApplyPort } = await import("/src/native/automation/automation-apply.ts");
      const { dbKeyPort } = await import("/src/native/automation/db-key.ts");
      const state = {
        key: { registered: null, hubId: "hub-1", usable: false },
        keys: [],
        tries: [],
        trial: null,
        saved: ${project},
        digest: 1,
        status: { hubId: "hub-1", openExecutions: [], stopped: [], standingRequests: [], uncertainRuns: [], batches: { keepsChanges: true, sending: { kind: "allowed" }, limit: 10_000, lines: [] } },
        applies: [],
        next: null,
        fail: null,
        hold: false,
        release: null,
      };
      const invoke = async (command, args) => {
        if (command === "server_automations") {
          if (state.fail) throw state.fail;
          return structuredClone(state.status);
        }
        if (command === "server_automations_saved")
          return { kind: "saved", saved: {
            projectId: ${JSON.stringify(PROJECT)},
            projectDigest: "digest-" + state.digest,
            automations: structuredClone(state.saved.automations ?? []),
          } };
        if (command === "server_automations_apply") {
          state.applies.push(args);
          if (state.hold) await new Promise((resolve) => { state.release = resolve; });
          if (state.next) {
            const answer = state.next;
            state.next = null;
            if (answer.throws) throw answer.throws;
            return answer;
          }
          const revision = (state.status.applied?.revision ?? 0) + 1;
          state.status.applied = {
            revision, appliedAtMs: Date.UTC(2026, 11, 19), appliedBy: "chief", hubId: "hub-1",
            projectId: ${JSON.stringify(PROJECT)}, projectDigest: args.projectDigest,
            automations: structuredClone(state.saved.automations ?? []),
          };
          state.status.onAppliedHub = true;
          return { kind: "applied", applied: {
            revision, hubId: "hub-1", warnings: [], openExecutions: state.status.openExecutions } };
        }
        if (command === "server_automation_batch_try") {
          state.tries.push(args);
          const answer = state.trial;
          if (answer.throws) throw answer.throws;
          return structuredClone(answer);
        }
        if (command === "server_db_key") return structuredClone(state.key);
        if (command === "server_db_key_register") {
          state.keys.push(args.secret);
          if (args.secret !== "bdb_good") throw "db_key_refused";
          state.key = { registered: { endpoint: "http://127.0.0.1:8722", hubId: "hub-1" }, hubId: "hub-1", usable: true };
          return { status: structuredClone(state.key), commands: ["batch_log"] };
        }
        if (command === "server_db_key_delete") {
          state.key = { registered: null, hubId: "hub-1", usable: false };
          return structuredClone(state.key);
        }
        throw new Error("unexpected " + command);
      };
      const projectFileService = {
        async open() {
          return { fileId: 7, file: new File([JSON.stringify(state.saved)], "process.json") };
        },
        async save(request) {
          state.saved = JSON.parse(new TextDecoder().decode(request.content));
          state.digest += 1;
          return { fileId: 7, fileName: "process.json" };
        },
        automations: automationApplyPort(invoke),
        dbKey: dbKeyPort(invoke),
      };
      window.__automations = state;
      mount(App, {target: document.getElementById("app"), props: { projectFileService }});`;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

const screen = (page: Page) =>
  page.getByRole("region", { name: "自動の処理", exact: true });
const table = (page: Page) =>
  screen(page).getByRole("table", { name: "自動の処理", exact: true });
const details = (page: Page) =>
  screen(page).getByRole("form", { name: "自動の処理の詳細", exact: true });
const section = (page: Page) =>
  screen(page).getByRole("region", { name: "server への適用", exact: true });
const applyButton = (page: Page) =>
  section(page).getByRole("button", { name: "server へ適用", exact: true });
const confirm = (page: Page) =>
  page.getByRole("dialog", { name: "自動の処理を server へ適用しますか" });
const message = (page: Page) =>
  section(page).locator("[data-automation-apply-message]");
const comparison = (page: Page) =>
  section(page).locator("[data-automation-comparison]");
const state = <T>(page: Page, read: string): Promise<T> =>
  page.evaluate(`window.__automations.${read}`) as Promise<T>;
const set = (page: Page, change: string) =>
  page.evaluate(`void (window.__automations.${change})`);

async function open(page: Page, automations: unknown[] = [], width = 1600) {
  await page.setViewportSize({ width, height: 1000 });
  await entry(page, automations);
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.keyboard.press("Control+o");
  await expect(page.getByTestId("project-status")).toHaveText(
    "Project を読み込みました。",
  );
  await chooseMenuItem(page, "表示", "自動の処理");
  await expect(section(page)).toBeVisible();
}
async function save(page: Page) {
  const before = await state<number>(page, "digest");
  await page.keyboard.press("Control+s");
  await expect.poll(() => state<number>(page, "digest")).toBe(before + 1);
}

for (const theme of ["light", "dark"] as const)
  test(`an automation is made, edited, saved and applied after the difference is confirmed (${theme})`, async ({
    page,
  }) => {
    await open(page);
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await expect(applyButton(page)).toBeDisabled();
    await screen(page)
      .getByRole("button", { name: "処理を追加", exact: true })
      .click();
    // 仮のタグのまま動かないよう、無効で作る。
    const enabled = table(page).getByRole("checkbox", {
      name: "新しい処理 を有効にする",
    });
    await expect(enabled).not.toBeChecked();
    const form = details(page);
    const field = (name: string) => form.getByLabel(name, { exact: true });
    // 選んだ合図で使う欄だけを出す。
    await expect(field("合図のタグ")).toBeVisible();
    await expect(field("周期（ms）")).toBeHidden();
    await expect(field("完了（done）のタグ")).toBeHidden();
    await field("いつ動かすか").selectOption("period");
    await expect(field("合図のタグ")).toBeHidden();
    await expect(field("周期（ms）")).toBeVisible();
    await expect(field("完了を PLC に返すか")).toBeHidden();
    await field("いつ動かすか").selectOption("risingEdge");

    await field("名前").fill("受付");
    await field("合図のタグ").fill("PLC.REQ");
    await field("完了を PLC に返すか").selectOption("yes");
    await field("完了（done）のタグ").fill("PLC.DONE");
    await field("書込先のタグ").fill("PLC.OUT");
    await field("書く値").selectOption("number");
    await field("書く数").fill("12.5");
    await page.screenshot({
      path: test.info().outputPath(`automation-form-${theme}.png`),
    });
    await form
      .getByRole("button", { name: "処理の変更を適用", exact: true })
      .click();
    const row = table(page).locator("tbody tr");
    await expect(row).toContainText("PLC.REQ の立ち上がり（完了を返す）");
    await row.getByRole("checkbox").check();
    await expect(
      section(page).locator("[data-automation-apply-unsaved]"),
    ).toBeVisible();

    await save(page);
    await expect(comparison(page)).toHaveText("まだ何も適用していません");
    expect(await state(page, "saved.automations[0]")).toMatchObject({
      name: "受付",
      enabled: true,
      trigger: { kind: "risingEdge", tag: "PLC.REQ" },
      handshake: { done: "PLC.DONE", requestOffTimeoutMs: 10000 },
      action: { kind: "write", target: "PLC.OUT", value: { constant: 12.5 } },
    });
    await applyButton(page).click();
    await expect(confirm(page)).toContainText("1 件（受付）");
    await expect(confirm(page)).toContainText("有効な処理 1 件");
    await expect(
      confirm(page).locator("[data-automation-confirm-hub]"),
    ).toHaveText("hub-1");
    await page.screenshot({
      path: test.info().outputPath(`automation-confirm-${theme}.png`),
    });
    expect(await state(page, "applies.length")).toBe(0);
    await confirm(page)
      .getByRole("button", { name: "適用", exact: true })
      .click();
    await expect(message(page)).toHaveText("版 1 を適用しました。");
    expect(await state(page, "applies")).toEqual([
      { fileId: 7, projectDigest: "digest-2", revision: 0, hubId: "hub-1" },
    ]);
    await expect(comparison(page)).toHaveText("同じ");
    await expect(applyButton(page)).toBeDisabled();
    await page.screenshot({
      path: test.info().outputPath(`automation-applied-${theme}.png`),
    });

    // 元に戻す・複製・削除。
    await screen(page)
      .getByRole("button", { name: "処理を複製", exact: true })
      .click();
    await expect(table(page).locator("tbody tr")).toHaveCount(2);
    await expect(
      table(page).getByRole("checkbox", { name: "受付 コピー を有効にする" }),
    ).not.toBeChecked();
    await page.keyboard.press("Control+z");
    await expect(table(page).locator("tbody tr")).toHaveCount(1);
    await table(page)
      .getByRole("button", { name: "受付 を選ぶ", exact: true })
      .click();
    await screen(page)
      .getByRole("button", { name: "処理を削除", exact: true })
      .click();
    await expect(table(page)).toHaveCount(0);
    await save(page);
    await applyButton(page).click();
    await expect(confirm(page)).toContainText("有効な処理はありません");
  });

for (const theme of ["light", "dark"] as const)
  test(`the key of the DB Commands is registered and deleted, and a batch record is applied again (${theme})`, async ({
    page,
  }) => {
    await open(page, [
      {
        ...REQUEST,
        action: {
          kind: "batchRecord",
          command: "batch_log",
          batchId: "PLC.LOT",
          values: [{ column: "a", tag: "PLC.A" }],
        },
      },
    ]);
    await chooseTheme(page, theme);
    const keys = screen(page).getByRole("region", {
      name: "DB 操作専用キー",
      exact: true,
    });
    const status = keys.locator("[data-db-key-status]");
    const answer = keys.locator("[data-db-key-message]");
    const input = keys.getByLabel("DB 操作専用キー", { exact: true });
    const press = (name: string) =>
      keys.getByRole("button", { name, exact: true }).click();
    await expect(status).toContainText("未登録");
    await input.fill("bdb_good");
    await press("登録");
    await expect(answer).toContainText("batch_log");
    await expect(status).toContainText("今の Hub で使えます");
    await expect(input).toHaveValue("");

    // 断られた鍵は、欄に残らず、前の鍵を置き換えない。
    await input.fill("bdb_other");
    await press("登録し直す");
    await expect(answer).toContainText("前に登録した鍵は、そのまま残ります");
    await expect(input).toHaveValue("");
    await expect(status).toContainText("今の Hub で使えます");
    expect(await state(page, "keys")).toEqual(["bdb_good", "bdb_other"]);

    // 同じ処理でも、DB Command の版を取り直すために適用し直せる。
    const again = confirm(page).locator("[data-automation-confirm-again]");
    for (const revision of [1, 2]) {
      await applyButton(page).click();
      await expect(again).toHaveCount(revision - 1);
      if (revision === 2)
        await page.screenshot({
          path: test.info().outputPath(`batch-again-${theme}.png`),
        });
      await confirm(page)
        .getByRole("button", { name: "適用", exact: true })
        .click();
      await expect(message(page)).toHaveText(`版 ${revision} を適用しました。`);
      await expect(comparison(page)).toHaveText("同じ");
    }

    await press("削除");
    await keys.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: test.info().outputPath(`db-key-${theme}.png`),
    });
    await press("キャンセル");
    await expect(status).toContainText("今の Hub で使えます");
    await press("削除");
    await press("削除する");
    await expect(status).toContainText("未登録");
  });

for (const theme of ["light", "dark"] as const)
  test(`a batch record is made from an automation, pasted and added to, and saved (${theme})`, async ({
    page,
  }) => {
    await open(page, [REQUEST]);
    await chooseTheme(page, theme);
    await table(page)
      .getByRole("button", { name: "受付 を選ぶ", exact: true })
      .click();
    const form = details(page);
    const field = (name: string) => form.getByLabel(name, { exact: true });
    const submit = form.getByRole("button", {
      name: "処理の変更を適用",
      exact: true,
    });
    await expect(field("DB Command の名前")).toBeHidden();
    await field("すること").selectOption("batchRecord");
    await expect(field("書込先のタグ")).toBeHidden();
    await field("DB Command の名前").fill("batch_log");
    await field("バッチの識別のタグ").fill("PLC.LOT");
    const values = field("記録する値");
    await values.fill("speed\tPLC.SPEED\ntemp");
    // 直す行を言い、入力はそのまま残る。
    await submit.click();
    await expect(page.getByTestId("project-status")).toContainText(
      "記録する値の 2 行目に",
    );
    await expect(values).toHaveValue("speed\tPLC.SPEED\ntemp");
    // タグの名前の末尾の空白は、足しても名前の一部のまま。
    await values.fill("speed\tPLC.SPEED ");
    // 1 行ずつも足せる。Enter でフォームごと適用しない。
    await field("足す列の名前").fill("temp");
    await field("足すタグ").fill("PLC.TEMP");
    await field("足すタグ").press("Enter");
    await expect(values).toHaveValue("speed\tPLC.SPEED \ntemp\tPLC.TEMP");
    await expect(field("足す列の名前")).toHaveValue("");
    await values.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: test.info().outputPath(`batch-form-${theme}.png`),
    });
    await submit.click();
    await save(page);
    expect(await state(page, "saved.automations[0].action")).toEqual({
      kind: "batchRecord",
      command: "batch_log",
      batchId: "PLC.LOT",
      values: [
        { column: "speed", tag: "PLC.SPEED " },
        { column: "temp", tag: "PLC.TEMP" },
      ],
    });

    // 要る合図を外すと断る。書込みへも戻せる。
    await field("完了を PLC に返すか").selectOption("no");
    await submit.click();
    await expect(page.getByTestId("project-status")).toContainText(
      "バッチ記録では、合図を",
    );
    await field("すること").selectOption("write");
    await field("書込先のタグ").fill("PLC.OUT");
    await submit.click();
    await save(page);
    expect(await state(page, "saved.automations[0].action.kind")).toBe("write");
  });

for (const theme of ["light", "dark"] as const)
  test(`a batch record is made from the template, and its signals are saved for the PLC (${theme})`, async ({
    page,
  }) => {
    await open(page, [REQUEST]);
    await chooseTheme(page, theme);
    const screenOf = screen(page);
    const sheet = screenOf.getByRole("button", {
      name: "PLC 向けの信号表を保存",
      exact: true,
    });
    await table(page)
      .getByRole("button", { name: "受付 を選ぶ", exact: true })
      .click();
    await expect(sheet).toHaveCount(0);
    await screenOf
      .getByRole("button", {
        name: "バッチ記録（ハンドシェイク）を追加",
        exact: true,
      })
      .click();
    const field = (name: string) =>
      details(page).getByLabel(name, { exact: true });
    await expect(field("すること")).toHaveValue("batchRecord");
    await expect(
      table(page).getByRole("checkbox", { name: "バッチ記録 を有効にする" }),
    ).not.toBeChecked();
    for (const [name, tag] of [
      ["合図のタグ", "L1.REQ"],
      ["完了（done）のタグ", "L1.DONE"],
      ["失敗（ng）のタグ", "L1.NG"],
      ["失敗の番号（errorCode）のタグ", "L1.ERR"],
      ["済んだ番号（doneId）のタグ", "L1.DONE_ID"],
      ["バッチの識別のタグ", "L1.LOT"],
    ])
      await field(name).fill(tag);
    await field("記録する値").fill("speed\tL1.SPEED\ntemp\tL1.TEMP");
    await page.screenshot({
      path: test.info().outputPath(`batch-template-${theme}.png`),
    });
    await details(page)
      .getByRole("button", { name: "処理の変更を適用", exact: true })
      .click();
    const downloading = page.waitForEvent("download");
    await sheet.click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe("信号表-バッチ記録.md");
    const text = await readFile((await download.path())!, "utf8");
    await save(page);
    // The sheet has the tags of the definition as it is saved.
    const saved = await state<any>(page, "saved.automations[1]");
    expect(saved.enabled).toBe(false);
    for (const tag of [
      saved.trigger.tag,
      saved.handshake.done,
      saved.handshake.ng,
      saved.handshake.errorCode,
      saved.handshake.doneId,
      saved.action.batchId,
      ...saved.action.values.map((value: { tag: string }) => value.tag),
    ])
      expect(text).toContain(`| \`${tag}\` |`);
    expect(text).not.toContain("TAG.");
    // The tags here are samples, not read from a Hub.
    expect(text).toContain("タグ一覧を読めていませんでした");

    // What is typed and not applied yet is settled first.
    await field("失敗の番号（errorCode）のタグ").fill("L1.CODE");
    const again = page.waitForEvent("download");
    await sheet.click();
    await page.getByRole("button", { name: "適用して続行" }).click();
    expect(await readFile((await (await again).path())!, "utf8")).toContain(
      "| `L1.CODE` |",
    );

    // Without the number that is done with, the list and the sheet say so.
    const row = table(page).locator("tbody tr").nth(1);
    await expect(row).not.toContainText("済んだ番号");
    await field("済んだ番号（doneId）のタグ").fill("");
    await details(page)
      .getByRole("button", { name: "処理の変更を適用", exact: true })
      .click();
    await expect(row).toContainText("済んだ番号（doneId）がありません");
    await field("済んだ番号（doneId）のタグ").scrollIntoViewIfNeeded();
    await page.screenshot({
      path: test.info().outputPath(`batch-no-number-${theme}.png`),
    });
    const without = page.waitForEvent("download");
    await sheet.click();
    expect(await readFile((await (await without).path())!, "utf8")).toContain(
      "済んだ番号を使わないことの制約",
    );
    // Only a batch record has it.
    await field("済んだ番号（doneId）のタグ").fill("L1.DONE_ID");
    await field("すること").selectOption("write");
    await expect(field("済んだ番号（doneId）のタグ")).toBeHidden();
    await field("書込先のタグ").fill("L1.OUT");
    await details(page)
      .getByRole("button", { name: "処理の変更を適用", exact: true })
      .click();
    await save(page);
    const written = await state<any>(page, "saved.automations[1]");
    expect(written.action.kind).toBe("write");
    expect(written.handshake.doneId).toBeUndefined();
  });

for (const theme of ["light", "dark"] as const)
  test(`a saved batch record is tried before it is applied (${theme})`, async ({
    page,
  }) => {
    await open(page, [
      {
        ...REQUEST,
        name: "ロットの記録",
        action: {
          kind: "batchRecord",
          command: "batch_log",
          batchId: "PLC.LOT",
          values: [
            { column: "speed", tag: "PLC.SPEED" },
            { column: "temp", tag: "PLC.TEMP" },
          ],
        },
      },
      {
        ...REQUEST,
        id: "0199f6a1-0000-7000-8000-0000000000b2",
        name: "書込み",
        trigger: { kind: "timer", periodMs: 1000 },
        handshake: undefined,
      },
    ]);
    await chooseTheme(page, theme);
    const trial = screen(page).getByRole("region", {
      name: "バッチ記録の確かめ",
      exact: true,
    });
    // バッチ記録だけを並べる。
    await expect(trial.getByRole("listitem")).toHaveCount(1);
    const press = () =>
      trial
        .getByRole("button", { name: "ロットの記録 を確かめる", exact: true })
        .click();
    const tags = ["PLC.REQ", "PLC.LOT", "PLC.SPEED", "PLC.TEMP"];
    const answer = (database: unknown, read: unknown) =>
      set(
        page,
        `trial = ${JSON.stringify({ kind: "tried", trial: { hubId: "hub-1", database, read } })}`,
      );
    await answer(
      { kind: "differs", problems: ["計測値「temp」はありません"] },
      {
        kind: "read",
        groups: [{ tags, problem: "read_not_one_request" }],
        batchId: { tag: "PLC.LOT" },
        values: [{ tag: "PLC.SPEED" }, { tag: "PLC.TEMP" }],
      },
    );
    await press();
    await expect(trial).toContainText("このままでは適用できません");
    await expect(trial).toContainText("計測値「temp」はありません");
    await expect(trial).toContainText("1 回の要求にまとまりません");
    await trial.getByText("1 回目のタグ（4 件）").click();
    await expect(trial).toContainText("PLC.REQ、PLC.LOT、PLC.SPEED、PLC.TEMP");
    expect(await state(page, "tries")).toEqual([
      { fileId: 7, projectDigest: "digest-1", automationId: ID },
    ]);
    await trial.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: test.info().outputPath(`batch-trial-bad-${theme}.png`),
    });

    await answer(
      {
        kind: "fits",
        contractVersion: "v-1",
        resend: false,
        recordName: "line_a",
      },
      {
        kind: "read",
        groups: [{ tags }],
        batchId: { tag: "PLC.LOT", value: 42, fits: true },
        values: [
          { tag: "PLC.SPEED", value: 1.5, fits: true },
          { tag: "PLC.TEMP", value: 1e300, fits: false },
        ],
      },
    );
    await press();
    await expect(trial).toContainText("記録の名前 line_a・版 v-1");
    await expect(trial).toContainText("無人の送り直し: 認めない");
    await expect(trial).toContainText("すべてのタグを読めました");
    await expect(trial).not.toContainText("このままでは適用できません");
    await expect(trial.locator("[data-batch-trial-misfits]")).toContainText(
      "temp",
    );
    await trial.getByText("読んだ値（2 列）").click();
    const row = trial.getByRole("row", { name: /PLC.LOT/ });
    await expect(row).toContainText("42");
    await expect(trial.getByRole("row", { name: /PLC.TEMP/ })).toContainText(
      "列に入りません",
    );
    await trial.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: test.info().outputPath(`batch-trial-good-${theme}.png`),
    });

    await answer(null, null);
    await set(page, 'trial = { throws: "forbidden" }');
    await press();
    await expect(trial).toContainText("管理者だけ");
    // 保存し直したら、前の結果を今の定義の結果として残さない。
    await table(page)
      .getByRole("checkbox", { name: "ロットの記録 を有効にする" })
      .uncheck();
    await save(page);
    await expect(trial.locator("[data-batch-trial]")).toHaveCount(0);
    expect(await state(page, "applies.length")).toBe(0);
  });

test("refusals are told apart from a lost answer, and nothing is sent again by itself", async ({
  page,
}) => {
  await open(page, [REQUEST]);
  await applyButton(page).click();
  await expect(confirm(page)).toBeVisible();
  await set(page, 'next = { kind: "refused", reason: "projectChanged" }');
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toContainText("適用していません");

  await set(
    page,
    'next = { kind: "rejected", error: { kind: "types", hubId: "h", message: "カタログにタグがありません: PLC.REQ" } }',
  );
  await applyButton(page).click();
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toContainText(
    "カタログにタグがありません: PLC.REQ。適用していません。",
  );

  await set(
    page,
    'next = { throws: { code: "server_stopped", message: "x" } }',
  );
  await applyButton(page).click();
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toContainText("適用できたか確かめられません");
  await expect(message(page)).not.toContainText("適用していません");
  // 自動で送り直さない。
  expect(await state(page, "applies.length")).toBe(3);

  // 状態を読めなければ、前の状態を出したままにしない。
  await set(page, 'fail = { code: "not_embedded", message: "x" }');
  await section(page)
    .getByRole("button", { name: "読み直す", exact: true })
    .click();
  await expect(section(page).getByRole("alert").first()).toContainText(
    "server を動かす端末の Editor",
  );
  await expect(applyButton(page)).toBeDisabled();
});

test("the open executions and another Project's definition are shown before the apply", async ({
  page,
}) => {
  await open(page, [REQUEST]);
  await page.evaluate((definition) => {
    const { status } = (window as any).__automations;
    status.applied = {
      revision: 4,
      appliedAtMs: 1,
      appliedBy: "chief",
      hubId: "hub-1",
      projectId: "other",
      projectDigest: "x",
      automations: [{ ...definition, id: "old", name: "前の処理" }],
    };
    status.onAppliedHub = true;
    status.openExecutions = [
      {
        runId: "run-1",
        automationId: "old",
        automationName: "前の処理",
        revision: 4,
        hubId: "hub-1",
        tags: { request: "OLD.REQ", done: "OLD.DONE" },
        state: "done",
        resultWrite: "accepted",
        startedAtMs: 1,
        updatedAtMs: 2,
      },
    ];
  }, REQUEST);
  await section(page)
    .getByRole("button", { name: "読み直す", exact: true })
    .click();
  await expect(comparison(page)).toHaveText(
    "別の Project の処理が適用されています",
  );
  await expect(section(page).locator("[data-automation-open]")).toContainText(
    "前の処理: 成功を返しました。OLD.REQ が落ちるのを待っています",
  );
  await applyButton(page).click();
  await expect(confirm(page)).toContainText("すべてこの");
  await expect(confirm(page)).toContainText("1 件（前の処理）");
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toContainText(
    "版 5 を適用しました。受付中の実行 1 件は",
  );
  expect(await state(page, "applies[0].revision")).toBe(4);
});

test("a Hub switched after the confirmation is shown, confirmed again and sent as the target", async ({
  page,
}) => {
  await open(page, [REQUEST]);
  const target = confirm(page).locator("[data-automation-confirm-hub]");
  const hubNow = section(page).locator("[data-automation-hub]");
  await applyButton(page).click();
  await expect(target).toHaveText("hub-1");
  await set(page, 'status.hubId = "hub-2"');
  await set(
    page,
    'next = { kind: "rejected", error: { kind: "hubChanged", hubId: "hub-2" } }',
  );
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toContainText("今の Hub: hub-2");
  await expect(message(page)).toContainText("適用していません");
  await expect(hubNow).toHaveText("hub-2");
  await applyButton(page).click();
  await expect(target).toHaveText("hub-2");
  await confirm(page)
    .getByRole("button", { name: "適用", exact: true })
    .click();
  await expect(message(page)).toHaveText("版 1 を適用しました。");
  expect(await state(page, "applies.map((row) => row.hubId)")).toEqual([
    "hub-1",
    "hub-2",
  ]);

  // つながっていなければ、適用先を確かめられないので押せない。
  await page.evaluate(() => {
    const { status } = (window as any).__automations;
    delete status.hubId;
    delete status.onAppliedHub;
    status.applied.automations = [];
  });
  await section(page)
    .getByRole("button", { name: "読み直す", exact: true })
    .click();
  await expect(hubNow).toContainText("つながっていません");
  await expect(applyButton(page)).toBeDisabled();
});

test("at the narrowest width the list and the details are stacked and the last control is reachable", async ({
  page,
}) => {
  const chained = {
    ...REQUEST,
    id: "0199f6a1-0000-7000-8000-0000000000b2",
    name: "連鎖",
    trigger: { kind: "timer", periodMs: 5000 },
    handshake: undefined,
    action: { kind: "write", target: "PLC.NEXT", value: { constant: 1 } },
  };
  const next = {
    ...chained,
    id: "0199f6a1-0000-7000-8000-0000000000c3",
    name: "次",
    trigger: { kind: "valueChanged", tag: "PLC.NEXT" },
    action: { kind: "write", target: "PLC.LAST", value: { tag: "PLC.IN" } },
  };
  await open(page, [REQUEST, chained, next], 700);
  // 書込先が別の処理の合図になることを、一覧で知らせる。
  await expect(
    table(page).locator(`tr[data-automation-id="${chained.id}"]`),
  ).toContainText("PLC.NEXT に書くと、「次」の合図になります。");
  await table(page)
    .getByRole("button", { name: "受付 を選ぶ", exact: true })
    .click();
  const submit = details(page).getByRole("button", {
    name: "処理の変更を適用",
    exact: true,
  });
  await submit.scrollIntoViewIfNeeded();
  await expect(submit).toBeInViewport();
  await applyButton(page).scrollIntoViewIfNeeded();
  await expect(applyButton(page)).toBeInViewport();
  const wide = await screen(page).evaluate(
    (element) => element.scrollWidth > element.clientWidth,
  );
  expect(wide).toBe(false);
});

test("a batch record is kept as it is while its other fields are edited", async ({
  page,
}) => {
  const batch = {
    ...REQUEST,
    action: {
      kind: "batchRecord",
      command: "batch_log",
      batchId: "PLC.LOT",
      values: [{ column: "speed", tag: "PLC.A" }],
    },
  };
  await open(page, [batch]);
  await table(page)
    .getByRole("button", { name: "受付 を選ぶ", exact: true })
    .click();
  const form = details(page);
  await expect(form.getByLabel("すること", { exact: true })).toHaveValue(
    "batchRecord",
  );
  await expect(form.getByLabel("書込先のタグ", { exact: true })).toBeHidden();
  await expect(form.getByLabel("記録する値", { exact: true })).toHaveValue(
    "speed\tPLC.A",
  );
  await form.getByLabel("名前", { exact: true }).fill("ロットの記録");
  await form
    .getByRole("button", { name: "処理の変更を適用", exact: true })
    .click();
  await expect(table(page).locator("tbody tr")).toContainText("ロットの記録");
  await save(page);
  expect(await state(page, "saved.automations")).toEqual([
    { ...batch, name: "ロットの記録" },
  ]);
});
