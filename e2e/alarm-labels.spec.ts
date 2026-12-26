import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { readFile } from "node:fs/promises";
import { openAlarmDefinitions } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

async function open(page: Page) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await openAlarmDefinitions(page);
}
async function saved(page: Page) {
  const downloading = page.waitForEvent("download");
  await page.keyboard.press("Control+s");
  return JSON.parse(await readFile((await (await downloading).path())!, "utf8"))
    .alarms;
}
const status = (page: Page) => page.getByTestId("project-status");
const labels = (page: Page) => page.locator("[data-alarm-labels]");
const details = (page: Page) =>
  page.getByRole("form", { name: "警報の定義の詳細", exact: true });
async function add(page: Page, what: string, name: string, key?: string) {
  const form = labels(page).getByRole("form", { name: `${what}の追加` });
  if (key) await form.getByLabel(`追加する${what}のキー`).fill(key);
  await form.getByLabel(`追加する${what}の名前`).fill(name);
  await form.getByRole("button", { name: `${what}を追加` }).click();
}
const row = (page: Page, key: string) =>
  labels(page).locator(`[data-alarm-class="${key}"]`);

test("classes, tables and label keys are made, used, retired and undone", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await open(page);
  // 作っていない Project では、節は閉じ、詳細に欄を出さない。
  await expect(labels(page)).not.toHaveAttribute("open", "");
  const names = page
    .getByRole("table", { name: "警報の定義", exact: true })
    .getByRole("button");
  await names.nth(1).click();
  await expect(details(page).getByLabel("種別", { exact: true })).toHaveCount(
    0,
  );

  await labels(page).locator("summary").click();
  await add(page, "種別", "工程", "process-event");
  await expect(row(page, "process-event")).toBeVisible();
  await row(page, "process-event")
    .getByLabel("工程 の重要度")
    .selectOption({ label: "低" });
  await row(page, "process-event")
    .getByLabel("工程 の ACK")
    .selectOption({ label: "不要（無音）" });
  const quiet = row(page, "process-event").getByLabel(
    "工程 を帯と件数に出さない",
  );
  await quiet.check();
  await expect(quiet).toBeChecked();
  await add(page, "区分", "エリア", "area");
  await add(page, "表", "運転の記録");
  const table = labels(page).getByRole("table", { name: "警報の表" });
  await table.getByLabel("運転の記録 の見せ方").selectOption("events");
  await table.getByLabel("運転の記録 に 工程 を載せる").check();

  // bit の警報で種別を選ぶと、重要度と ACK の欄に標準が入る。
  const form = details(page);
  await form.getByLabel("種別", { exact: true }).selectOption("process-event");
  await expect(form.getByLabel("重要度", { exact: true })).toHaveValue("low");
  await expect(form.getByLabel("ACK の要否")).toHaveValue("none");
  await form.getByLabel("エリア（区分）").fill("A棟");
  await form.getByRole("button", { name: "警報の定義を適用" }).click();
  await expect(status(page)).toContainText("変更を適用しました");

  const made = await saved(page);
  expect(made).toMatchObject({
    classes: [
      {
        key: "process-event",
        name: "工程",
        severity: "low",
        ackMode: "none",
      },
    ],
    labelKeys: [{ key: "area", name: "エリア" }],
    tables: [
      { name: "運転の記録", classes: ["process-event"], view: "events" },
    ],
  });
  expect(made.definitions[1]).toMatchObject({
    severity: "low",
    ackMode: "none",
    labels: { class: "process-event", area: "A棟" },
  });

  // 標準を変えても警報は変わらず、当てる操作で変わる。
  await row(page, "process-event")
    .getByLabel("工程 の重要度")
    .selectOption({ label: "中" });
  await expect(form.getByLabel("重要度", { exact: true })).toHaveValue("low");
  await row(page, "process-event")
    .getByRole("button", { name: "この種別の 1 件にも当てる…" })
    .click();
  await labels(page).getByRole("button", { name: "1 件に当てる" }).click();
  await expect(form.getByLabel("重要度", { exact: true })).toHaveValue(
    "medium",
  );

  // 使わない: 件数を示し、警報と表から外す。1 回の「元に戻す」で両方戻る。
  await row(page, "process-event")
    .getByRole("button", { name: "使わない…" })
    .click();
  const confirm = labels(page).getByRole("group", {
    name: "種別・区分の確認",
  });
  await expect(confirm).toContainText("1 件の警報と、表から外れます");
  await confirm.getByRole("button", { name: "使わないようにする" }).click();
  await expect(row(page, "process-event")).toContainText("（使わない）");
  await expect(form.getByLabel("種別", { exact: true })).toHaveCount(0);
  const retired = await saved(page);
  expect(retired.definitions[1].labels).toEqual({ area: "A棟" });
  expect(retired.tables[0].classes).toEqual([]);
  await page.locator("[data-alarm-labels] summary").focus();
  await page.keyboard.press("Control+z");
  await expect(form.getByLabel("種別", { exact: true })).toHaveValue(
    "process-event",
  );
  const undone = await saved(page);
  expect(undone.definitions[1].labels).toEqual({
    class: "process-event",
    area: "A棟",
  });
  expect(undone.tables[0].classes).toEqual(["process-event"]);

  // 使わないキーを足し直すと、前の項目を戻すか聞く。
  await row(page, "process-event")
    .getByRole("button", { name: "使わない…" })
    .click();
  await confirm.getByRole("button", { name: "使わないようにする" }).click();
  await add(page, "種別", "別の意味", "Process-Event");
  await expect(confirm).toContainText("使わない種別「工程」のものです");
  await confirm.getByRole("button", { name: "戻す" }).click();
  await expect(row(page, "process-event")).not.toContainText("（使わない）");
  await expect(
    labels(page).getByRole("table", { name: "警報の種別" }).locator("tbody tr"),
  ).toHaveCount(1);
});

test("typed values are applied before another operation, and counted", async ({
  page,
}) => {
  await open(page);
  await labels(page).locator("summary").click();
  await add(page, "種別", "工程", "process");
  await add(page, "表", "記録");
  // 名前を入れて Enter を押さずに、同じ行の別の欄を変える（#709 レビュー）。
  await row(page, "process").getByLabel("種別の名前").fill("運転");
  await row(page, "process")
    .getByLabel(/ の重要度$/)
    .selectOption({ label: "低" });
  const table = labels(page).getByRole("table", { name: "警報の表" });
  await table.getByLabel("表の名前").fill("運転の記録");
  await table.getByLabel(/ の見せ方$/).selectOption("events");
  await expect(table.getByLabel("運転の記録 の見せ方")).toHaveValue("events");
  await table.getByLabel("表の名前").fill("日誌");
  await table.getByLabel(/ に 運転 を載せる$/).check();
  await expect(table.getByLabel("日誌 に 運転 を載せる")).toBeChecked();
  expect(await saved(page)).toMatchObject({
    classes: [{ key: "process", name: "運転", severity: "low" }],
    tables: [{ name: "日誌", view: "events", classes: ["process"] }],
  });

  // 詳細で選んだだけの種別も、確認の件数に入る。
  await page
    .getByRole("table", { name: "警報の定義", exact: true })
    .getByRole("button")
    .nth(1)
    .click();
  const chosen = details(page).getByLabel("種別", { exact: true });
  await chosen.selectOption("process");
  await row(page, "process").getByRole("button", { name: "使わない…" }).click();
  const confirm = labels(page).getByRole("group", {
    name: "種別・区分の確認",
  });
  await expect(confirm).toContainText("1 件の警報と、表から外れます");
  // 確かめている間に変えたら、新しい件数でもう一度聞く。
  await chosen.selectOption("");
  const retire = confirm.getByRole("button", { name: "使わないようにする" });
  await retire.click();
  await expect(confirm).toContainText("0 件の警報と、表から外れます");
  await expect(confirm).toContainText("内容が変わりました");
  await retire.click();
  await expect(row(page, "process")).toContainText("（使わない）");
});

test("the definitions are filtered, also those imported from a CSV", async ({
  page,
}) => {
  await open(page);
  const filters = page.getByRole("group", { name: "警報の定義の絞り込み" });
  await expect(filters).toHaveCount(0);
  await labels(page).locator("summary").click();
  await add(page, "種別", "工程", "process");
  await add(page, "区分", "エリア", "area");
  const many = Array.from(
    { length: 30 },
    (_, n) => `点 ${n + 1},bit,L.P${n + 1},process,${n < 10 ? "A" : "B"}棟`,
  );
  await page.getByLabel("警報の定義の CSV", { exact: true }).setInputFiles({
    name: "alarms.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(
      `名前,種類,タグ,種別,区分:area（棟）\n${many.join("\n")}\n`,
    ),
  });
  const confirm = page.getByRole("group", { name: "CSV の取り込みの確認" });
  await expect(confirm).toContainText("CSV では「棟」、今は「エリア」です");
  await confirm.getByRole("button", { name: "取り込む", exact: true }).click();
  const rows = page
    .getByRole("table", { name: "警報の定義", exact: true })
    .locator("tbody tr");
  await expect(rows).toHaveCount(32);
  await filters.getByLabel("エリアで絞る").selectOption({ label: "A棟" });
  await expect(rows).toHaveCount(10);
  await expect(filters).toContainText("10 / 32 件");
  await filters.getByLabel("エリアで絞る").selectOption({ label: "（なし）" });
  await expect(rows).toHaveCount(2);
  await filters.getByLabel("種別で絞る").selectOption({ label: "工程" });
  await expect(rows).toHaveCount(0);
  // 足した警報は、絞り込みを外して見せる。
  await page.getByRole("button", { name: "bit の警報を追加" }).click();
  await expect(rows).toHaveCount(33);
  // 絞っていた値を使わなくすると、その絞り込みは外れる。
  await filters.getByLabel("種別で絞る").selectOption({ label: "工程" });
  await expect(rows).toHaveCount(30);
  await row(page, "process").getByRole("button", { name: "使わない…" }).click();
  await labels(page)
    .getByRole("button", { name: "使わないようにする" })
    .click();
  await expect(rows).toHaveCount(33);
});

test("a typed name is kept by the save, and a duplicate is refused", async ({
  page,
}) => {
  await open(page);
  await labels(page).locator("summary").click();
  await add(page, "種別", "重故障", "major");
  await add(page, "種別", "軽故障", "minor");
  const name = row(page, "minor").getByLabel("種別の名前");
  await name.fill("重故障");
  await name.press("Enter");
  await expect(status(page)).toContainText("警報の種別の名前が重複しています");
  await name.fill("注意");
  expect((await saved(page)).classes[1]).toMatchObject({
    key: "minor",
    name: "注意",
  });
});

test("the names are translated next to the original", async ({ page }) => {
  await open(page);
  await labels(page).locator("summary").click();
  await add(page, "種別", "重故障", "major");
  await add(page, "種別", "軽故障", "minor");
  await add(page, "区分", "エリア", "area");
  await add(page, "表", "故障");
  const translation = (key: string) =>
    row(page, key).getByLabel("種別の訳（英語）");
  await translation("major").fill("Fault");
  await translation("major").press("Enter");
  await expect(translation("major")).toHaveValue("Fault");
  // 確定した訳は、同じ行のほかの欄を変えても残る。
  await row(page, "major")
    .getByLabel("重故障 の重要度")
    .selectOption({ label: "低" });
  // 同じ訳は断らず、知らせる。
  await translation("minor").fill("Fault");
  await translation("minor").press("Enter");
  await expect(row(page, "minor")).toContainText("「重故障」も同じ訳です。");
  await labels(page).getByLabel("区分の訳（英語）").fill("Area");
  await labels(page).getByLabel("表の訳（英語）").fill("Faults");
  // 適用していない訳も、保存で確定する。
  expect(await saved(page)).toMatchObject({
    classes: [
      { key: "major", severity: "low", nameTranslations: { en: "Fault" } },
      { key: "minor", nameTranslations: { en: "Fault" } },
    ],
    labelKeys: [{ name: "エリア", nameTranslations: { en: "Area" } }],
    tables: [{ name: "故障", nameTranslations: { en: "Faults" } }],
  });
  await translation("minor").fill("");
  await translation("minor").press("Enter");
  await expect(row(page, "minor")).not.toContainText("同じ訳");
  expect((await saved(page)).classes[1]).not.toHaveProperty("nameTranslations");
});
