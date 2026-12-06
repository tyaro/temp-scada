import { expect, test, type Page } from "@playwright/test";

/**
 * The scada-server entry of the desktop Editor (S9b-2b, scada-server core
 * design §3-4, §3-12) against a mock host with the wire shapes of
 * `server.rs` / `launch.rs`: the header badge, the status window and the
 * connection setting, saved for the next start.
 */
const SERVICE_ID = "0190a0b0-0000-7000-8000-000000000001";

async function mockHost(
  page: Page,
  stored: Record<string, unknown> = { setting: { mode: "local" } },
) {
  await page.addInitScript(
    ({ stored, serviceId }) => {
      const host = {
        sets: [] as unknown[],
        refuseUrl: "https://scada-a/api",
      };
      Object.assign(window, { __serverHost: host });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          invoke: async (command: string, args?: Record<string, any>) => {
            switch (command) {
              case "hub_saved_endpoint":
                return null;
              case "server_status":
                return {
                  mode: "local",
                  state: "embedded",
                  server: {
                    serviceId,
                    instanceId: "0190a0b0-0000-7000-8000-000000000002",
                    version: "0.37.0",
                    uptimeMs: 5000,
                    phase: "commissioning",
                    listen: [],
                  },
                };
              case "server_connection_get":
                return stored;
              case "server_connection_set": {
                const setting = args!.setting;
                if (setting.url === host.refuseUrl)
                  throw { code: "invalid_setting", message: "path" };
                host.sets.push(setting);
                return null;
              }
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    { stored, serviceId: SERVICE_ID },
  );
}

const sets = (page: Page) =>
  page.evaluate(() => (window as any).__serverHost.sets as unknown[]);

test("Editor shows this terminal's server and saves a shared setting for the next start", async ({
  page,
}) => {
  await mockHost(page);
  await page.goto("/");
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toHaveText("server: この端末");
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator("[data-server-service-id]")).toHaveText(SERVICE_ID);
  const form = win.locator("[data-server-setting]");
  await expect(form.locator("[data-server-mode-local]")).toBeChecked();

  await form.locator("[data-server-mode-shared]").check();
  await form.locator("[data-server-url]").fill("https://scada-a/api");
  await form.locator("[data-server-service-id-input]").fill("not-a-uuid");
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save-issue]")).toContainText(
    "serviceId",
  );
  expect(await sets(page)).toEqual([]);

  // The host refuses a URL with a path.
  await form.locator("[data-server-service-id-input]").fill(SERVICE_ID);
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save-issue]")).toContainText("パス");

  await form.locator("[data-server-url]").fill("https://scada-a.local:8740");
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-saved]")).toContainText(
    "次の起動から",
  );
  expect(await sets(page)).toEqual([
    {
      mode: "shared",
      url: "https://scada-a.local:8740",
      serviceId: SERVICE_ID,
    },
  ]);
  // The running terminal does not switch.
  await expect(entry).toHaveText("server: この端末");

  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await expect(entry).toBeFocused();
});

test("a lost setting is shown and can be stored again", async ({ page }) => {
  await mockHost(page, {
    error: { code: "setting_missing", message: "missing" },
  });
  await page.goto("/");
  await page.locator(".app-header [data-server-entry]").click();
  const form = page.locator("[data-server-setting]");
  await expect(form.locator("[data-server-setting-issue]")).toContainText(
    "設定し直して",
  );
  await expect(form.locator("[data-server-mode-local]")).toBeChecked();
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-saved]")).toBeVisible();
  await expect(form.locator("[data-server-setting-issue]")).toHaveCount(0);
  expect(await sets(page)).toEqual([{ mode: "local" }]);
});
