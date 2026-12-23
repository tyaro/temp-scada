import { test, expect } from "@playwright/test";
import { openProject } from "./helpers/project-files";

// `scada-model convert`（#609）の出力を、ブラウザの復号も含めて実際に開く。
test("a converted package opens as a current Project and runs with its image", async ({
  page,
}) => {
  await page.goto("/");
  const upgrade = page.getByText("0.38.0 へ別名保存");
  await openProject(page, "examples/symbol-image.bantoscada");
  await expect(upgrade).toBeVisible();

  await openProject(page, "examples/symbol-image-converted.bantoscada");
  await expect(upgrade).toHaveCount(0);
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(view.locator("image").first()).toHaveAttribute("href", /^blob:/);
});
