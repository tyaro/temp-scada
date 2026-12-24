import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/process.project.json" with { type: "json" };
import { openAlarmDefinitions } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

const [t01] = sample.alarms.definitions;
const rows = (page: Page) =>
  page
    .getByRole("table", { name: "警報の定義", exact: true })
    .locator("tbody tr");
const confirmation = (page: Page) =>
  page.getByRole("group", { name: "CSV の取り込みの確認", exact: true });
const choose = (page: Page, text: string) =>
  page.getByLabel("警報の定義の CSV", { exact: true }).setInputFiles({
    name: "alarms.csv",
    mimeType: "text/csv",
    buffer: Buffer.from(text),
  });

test("警報の定義を CSV に書き出し、数百件を差分を確かめて取り込み、1 回で元に戻す", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await openProject(page, {
    name: "process.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await openAlarmDefinitions(page);
  await expect(rows(page)).toHaveCount(2);

  const downloading = page.waitForEvent("download");
  await page
    .getByRole("button", { name: "CSV に書き出す", exact: true })
    .click();
  const download = await downloading;
  expect(download.suggestedFilename()).toBe("alarm-definitions.csv");
  const saved = await readFile((await download.path())!, "utf8");
  await choose(page, saved);
  await expect(confirmation(page)).toContainText(
    "足す警報 0 件・変わる警報 0 件・同じ警報 2 件",
  );
  const apply = confirmation(page).getByRole("button", {
    name: "取り込む",
    exact: true,
  });
  await expect(apply).toBeDisabled();

  // 誤りがあれば、行番号と理由を示して取り込ませない。
  const head = "id,名前,種類,タグ,重要度,H の値\n";
  await choose(page, `${head},A,bit,T.A,高,\n,B,bit,T.B,最高,\n`);
  await expect(
    confirmation(page).getByRole("list", { name: "CSV の問題" }),
  ).toHaveText("3 行目: 「重要度」の「最高」は使えません（高・中・低）");
  await expect(apply).toBeDisabled();

  const many = Array.from(
    { length: 300 },
    (_, n) => `,停止 ${n + 1},bit,Line.Stop${n + 1},中,`,
  );
  await choose(
    page,
    `${head}${t01.id},${t01.name},しきい値,${t01.source.tag},,75\n${many.join("\n")}\n`,
  );
  await expect(confirmation(page)).toContainText(
    "足す警報 300 件・変わる警報 1 件・同じ警報 0 件。CSV に無い 1 件はそのまま残ります。",
  );
  await confirmation(page).getByText("変わる警報の内容").click();
  await expect(confirmation(page)).toContainText(`${t01.name}: H の値 70→75`);
  await apply.click();
  await expect(confirmation(page)).toHaveCount(0);
  await expect(rows(page)).toHaveCount(302);
  await page
    .getByRole("button", { name: "停止 300 を選ぶ", exact: true })
    .click();
  await expect(
    page
      .getByRole("form", { name: "警報の定義の詳細", exact: true })
      .getByLabel("タグの外部名", { exact: true }),
  ).toHaveValue("Line.Stop300");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "元に戻す" }).first().click();
  await expect(rows(page)).toHaveCount(2);
});
