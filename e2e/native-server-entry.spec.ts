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
  holdGet = false,
  holdSet = false,
  /** The server's `HubLink` state (terminal connection §3.3); none by default. */
  hubState: string | null = null,
) {
  await page.addInitScript(
    ({ stored, serviceId, holdGet, holdSet, hubState }) => {
      let release = () => {};
      const held = holdGet
        ? new Promise<void>((resolve) => (release = resolve))
        : Promise.resolve();
      let releaseSet = () => {};
      const setHeld = holdSet
        ? new Promise<void>((resolve) => (releaseSet = resolve))
        : Promise.resolve();
      const host = {
        sets: [] as unknown[],
        refuseUrl: "https://scada-a/api",
        release: () => release(),
        releaseSet: () => releaseSet(),
        gets: 0,
      };
      Object.assign(window, { __serverHost: host });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback: () => 0,
          invoke: async (command: string, args?: Record<string, any>) => {
            switch (command) {
              case "hub_saved_endpoint":
              case "plugin:event|listen":
              case "plugin:event|unlisten":
                return null;
              case "server_terminals":
              case "server_pairings":
                return [];
              // The LAN browse of the shared setting (段階 2 D2).
              case "server_discover_start":
              case "server_discover_list":
                return { session: 1, state: "public_only", candidates: [] };
              case "server_discover_stop":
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
                    ...(hubState
                      ? { hub: { state: hubState, hubId: null, generation: 1 } }
                      : {}),
                  },
                };
              case "server_connection_get":
                host.gets += 1;
                await held;
                return stored;
              case "server_connection_set": {
                const setting = args!.setting;
                if (setting.url === host.refuseUrl)
                  throw { code: "invalid_setting", message: "path" };
                host.sets.push(setting);
                await setHeld;
                stored = { setting };
                return null;
              }
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    { stored, serviceId: SERVICE_ID, holdGet, holdSet, hubState },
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

  // https needs the server's certificate fingerprint (S9b-4b2); its shape
  // is checked before sending.
  await form.locator("[data-server-service-id-input]").fill(SERVICE_ID);
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save-issue]")).toContainText(
    "証明書の指紋",
  );
  const fingerprint = form.locator("[data-server-fingerprint-input]");
  await fingerprint.fill("AB".repeat(32));

  // The host refuses a URL with a path (and a host name).
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save-issue]")).toContainText("パス");

  await form.locator("[data-server-url]").fill("https://192.168.0.10:8740");
  await fingerprint.fill("ab:cd");
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save-issue]")).toContainText("32 組");
  expect(await sets(page)).toEqual([]);
  // Read with or without colons, in either case.
  await fingerprint.fill("ab".repeat(32));
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-saved]")).toContainText(
    "次の起動から",
  );
  expect(await sets(page)).toEqual([
    {
      mode: "shared",
      url: "https://192.168.0.10:8740",
      serviceId: SERVICE_ID,
      certificateFingerprint: Array(32).fill("AB").join(":"),
    },
  ]);
  // Plain http (this computer only) takes no fingerprint.
  await form.locator("[data-server-url]").fill("http://127.0.0.1:8731");
  await expect(fingerprint).toHaveCount(0);
  // The running terminal does not switch.
  await expect(entry).toHaveText("server: この端末");

  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await expect(entry).toBeFocused();
});

test("a lost setting is shown and is stored again only after a mode is chosen (#484)", async ({
  page,
}) => {
  await mockHost(page, {
    error: { code: "setting_missing", message: "missing" },
  });
  await page.goto("/");
  await page.locator(".app-header [data-server-entry]").click();
  const form = page.locator("[data-server-setting]");
  await expect(form.locator("[data-server-setting-issue]")).toContainText(
    "設定し直して",
  );
  // No default is offered for a setting that could not be read.
  await expect(form.locator("[data-server-mode-local]")).not.toBeChecked();
  await expect(form.locator("[data-server-mode-shared]")).not.toBeChecked();
  await expect(form.locator("[data-server-save]")).toBeDisabled();
  await form.locator("[data-server-mode-local]").check();
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-saved]")).toBeVisible();
  await expect(form.locator("[data-server-setting-issue]")).toHaveCount(0);
  expect(await sets(page)).toEqual([{ mode: "local" }]);
});

test("the setting cannot be changed or saved until the stored one is read (#484)", async ({
  page,
}) => {
  await mockHost(
    page,
    {
      setting: {
        mode: "shared",
        url: "https://scada-a.local:8740",
        serviceId: SERVICE_ID,
      },
    },
    true,
  );
  await page.goto("/");
  await page.locator(".app-header [data-server-entry]").click();
  const form = page.locator("[data-server-setting]");
  await expect(form.locator("[data-server-setting-loading]")).toBeVisible();
  await expect(form.locator("[data-server-save]")).toBeDisabled();
  await expect(form.locator("[data-server-mode-local]")).toBeDisabled();
  await form.locator("[data-server-save]").click({ force: true });
  expect(await sets(page)).toEqual([]);

  await page.evaluate(() => (window as any).__serverHost.release());
  await expect(form.locator("[data-server-setting-loading]")).toHaveCount(0);
  await expect(form.locator("[data-server-mode-shared]")).toBeChecked();
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://scada-a.local:8740",
  );
  await expect(form.locator("[data-server-save]")).toBeEnabled();
  // The note does not promise that writes stop (#484 owner P1).
  await expect(form.locator("[data-server-shared-note]")).toContainText(
    "書込みは止まりません",
  );
  expect(await sets(page)).toEqual([]);
});

test("reopened while a save is in flight, the window reads the saved setting after it (#484)", async ({
  page,
}) => {
  await mockHost(page, { setting: { mode: "local" } }, false, true);
  await page.goto("/");
  const entry = page.locator(".app-header [data-server-entry]");
  await entry.click();
  const form = page.locator("[data-server-setting]");
  await expect(form.locator("[data-server-mode-local]")).toBeChecked();
  await form.locator("[data-server-mode-shared]").check();
  await form.locator("[data-server-url]").fill("https://192.168.0.10:8740");
  await form.locator("[data-server-service-id-input]").fill(SERVICE_ID);
  await form.locator("[data-server-fingerprint-input]").fill("AB".repeat(32));
  await form.locator("[data-server-save]").click();
  await expect(form.locator("[data-server-save]")).toBeDisabled();

  // Closed and reopened before the save settles.
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-server-status-window]")).toHaveCount(0);
  await entry.click();
  await expect(form.locator("[data-server-setting-loading]")).toBeVisible();
  await expect(form.locator("[data-server-save]")).toBeDisabled();
  // The reread waits for the save: nothing was read since the first open.
  expect(await page.evaluate(() => (window as any).__serverHost.gets)).toBe(1);

  await page.evaluate(() => (window as any).__serverHost.releaseSet());
  await expect(form.locator("[data-server-setting-loading]")).toHaveCount(0);
  await expect(form.locator("[data-server-mode-shared]")).toBeChecked();
  await expect(form.locator("[data-server-url]")).toHaveValue(
    "https://192.168.0.10:8740",
  );
  await expect(form.locator("[data-server-fingerprint-input]")).toHaveValue(
    Array(32).fill("AB").join(":"),
  );
  await expect(form.locator("[data-server-save]")).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__serverHost.gets)).toBe(2);
});

test("a server that cannot reach the Hub says so in the header and the status window (§3.3)", async ({
  page,
}) => {
  await mockHost(page, undefined, false, false, "unreachable");
  await page.goto("/");
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toHaveText(
    "server: この端末（server から Hub に届きません）",
  );
  await expect(entry).toHaveAttribute("title", /server から Hub に届きません/);
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator("[data-server-hub-reason]")).toHaveText(
    "server から Hub に届きません",
  );
  // The server itself is reached: not the first step's reason.
  await expect(win.locator("[data-server-reason]")).toHaveCount(0);
});
