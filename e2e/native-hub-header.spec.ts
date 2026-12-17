import { expect, test } from "@playwright/test";

test("native Hub controls stay in the header and reveal connection details", async ({
  page,
}) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      value: {
        invoke: async (
          command: string,
          args?: { explicitReconnect?: boolean },
        ) => {
          if (command === "auth_phase")
            return {
              phase: "initializing",
              authDisabled: true,
              hasAdmin: false,
            };
          if (command === "auth_resolve")
            return {
              identity: { id: "local", name: "ローカル", role: "admin" },
              kind: "local",
              checked: 1,
              current: 1,
              stale: false,
            };
          if (command === "hub_saved_endpoint") return "http://127.0.0.1:8722";
          if (command === "hub_change_check") return "permit";
          if (command === "hub_connect")
            return {
              state: "offline",
              cause: args?.explicitReconnect ? "explicit" : "startup",
            };
          if (command === "hub_disconnect") return null;
          throw new Error(`Unexpected command: ${command}`);
        },
      },
    });
  });

  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto("/");
  const summary = page.locator(".app-header .hub-connection summary");
  await expect(summary).toContainText("Hub");
  await expect(summary).toContainText("要確認");
  // One Hub state in the header: the browser-only badge is not repeated.
  await expect(page.locator(".app-header")).not.toContainText("Hub 未接続");
  await expect(page.locator("#hub-endpoint")).toBeHidden();
  await expect(page.locator("main")).toBeVisible();
  const hubBounds = await summary.boundingBox();
  const menuBounds = await page.getByRole("menubar").boundingBox();
  expect(
    hubBounds && menuBounds && hubBounds.x + hubBounds.width < menuBounds.x,
  ).toBe(true);

  await summary.click();
  await expect(page.getByLabel("Hub 接続先")).toHaveValue(
    "http://127.0.0.1:8722",
  );
  await expect(
    page.getByRole("status").filter({ hasText: "Hub接続: offline / startup" }),
  ).toBeVisible();
  const connect = page.getByRole("button", { name: "接続", exact: true });
  await expect(connect).toHaveAccessibleDescription(/公開済みの書込可能なタグ/);
  await connect.click();
  await expect(
    page.getByRole("status").filter({ hasText: "Hub接続: offline / explicit" }),
  ).toBeVisible();
  await page.locator(".app-header").click({ position: { x: 800, y: 4 } });
  await expect(page.locator("#hub-endpoint")).toBeHidden();
  await summary.click();
  await page.getByLabel("Hub 接続先").press("Escape");
  await expect(page.locator("#hub-endpoint")).toBeHidden();
  await summary.click();
  await page.getByRole("button", { name: "切断", exact: true }).click();
  await expect(summary).toContainText("未接続");
  await expect(
    page.getByRole("status").filter({ hasText: "切断しました" }),
  ).toBeVisible();

  // Full screen hides the header; the toolbar keeps a read-only Hub badge.
  await page.keyboard.press("Escape");
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page
    .getByRole("button", { name: "全画面で表示確認", exact: true })
    .click();
  await expect(page.locator(".app-header")).toBeHidden();
  await expect(
    page.getByRole("group", { name: "接続と記録の状態" }),
  ).toContainText("Hub 未接続");
});
