import { expect, test, type Page } from "@playwright/test";

/**
 * The terminals of the scada-server in the desktop windows (S9b-3b2,
 * scada-server core design §3-6, §3-12) against a mock host with the wire
 * shapes of `server.rs` / `launch.rs`: the server terminal lists, issues a
 * code and revokes; a shared terminal registers; the header follows the
 * host's `server_status_changed` event without the window open (#486 owner).
 */
const SERVICE_ID = "0190a0b0-0000-7000-8000-000000000001";

type Status = Record<string, unknown>;

async function mockHost(page: Page, initial: Status) {
  await page.addInitScript(
    ({ initial, serviceId }) => {
      const callbacks = new Map<number, (event: unknown) => void>();
      const listeners = new Map<number, { event: string; handler: number }>();
      let nextId = 0;
      const host = {
        status: initial as Record<string, unknown>,
        terminals: [] as Record<string, unknown>[],
        calls: [] as [string, unknown][],
        registerError: null as unknown,
        emit() {
          for (const [id, l] of listeners)
            if (l.event === "server_status_changed")
              callbacks.get(l.handler)?.({
                event: l.event,
                id,
                payload: null,
              });
        },
      };
      Object.assign(window, { __serverHost: host });
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback(callback: (event: unknown) => void) {
            const id = ++nextId;
            callbacks.set(id, callback);
            return id;
          },
          invoke: async (command: string, args?: Record<string, any>) => {
            switch (command) {
              case "plugin:event|listen": {
                const id = ++nextId;
                listeners.set(id, {
                  event: args!.event,
                  handler: args!.handler,
                });
                return id;
              }
              case "plugin:event|unlisten":
              case "hub_saved_endpoint":
                return null;
              case "server_status":
                return host.status;
              case "server_connection_get":
                return {
                  setting:
                    host.status.mode === "shared"
                      ? {
                          mode: "shared",
                          url: "http://127.0.0.1:8731",
                          serviceId,
                        }
                      : { mode: "local" },
                };
              case "server_terminals":
                host.calls.push([command, null]);
                return structuredClone(host.terminals);
              case "server_enrollment_code_issue":
                host.calls.push([command, null]);
                return { code: "ABCD-EFGH-JKLM", expiresInSecs: 600 };
              case "server_terminal_revoke": {
                host.calls.push([command, args]);
                const t = host.terminals.find((t) => t.id === args!.id);
                if (t) {
                  t.revokedAtMs = Date.now();
                  t.connections = 0;
                }
                return null;
              }
              case "server_register":
                host.calls.push([command, args]);
                if (host.registerError) throw host.registerError;
                return { terminalId: "0190a0b0-0000-7000-8000-0000000000bb" };
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    { initial, serviceId: SERVICE_ID },
  );
  await page.goto("/");
}

const embedded: Status = {
  mode: "local",
  state: "embedded",
  server: {
    serviceId: SERVICE_ID,
    instanceId: "0190a0b0-0000-7000-8000-000000000002",
    version: "0.37.0",
    uptimeMs: 5000,
    phase: "commissioning",
    listen: ["http://127.0.0.1:8731"],
  },
};

const sharedTarget = { url: "http://127.0.0.1:8731", serviceId: SERVICE_ID };

const shared = (reason: string): Status => ({
  mode: "shared",
  state: "disconnected",
  reason,
  message: reason,
  target: sharedTarget,
});

/** Changes the mock host and sends its change event. */
async function hostChanges(page: Page, change: string) {
  await page.evaluate((change) => {
    const host = (window as any).__serverHost;
    new Function("host", change)(host);
    host.emit();
  }, change);
}

const calls = (page: Page) =>
  page.evaluate(() => (window as any).__serverHost.calls as [string, any][]);

test("the server terminal lists terminals, issues a code and revokes after confirming", async ({
  page,
}) => {
  await mockHost(page, embedded);
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const list = win.locator("[data-server-terminals]");
  await expect(list.locator("[data-server-terminals-empty]")).toBeVisible();

  // A terminal registers and subscribes: the open window reads the list again.
  await hostChanges(
    page,
    `host.terminals.push({ id: "t-b", name: "B 端末", registeredAtMs: Date.now(), revokedAtMs: null, connections: 1 });`,
  );
  const row = list.locator('[data-server-terminal="t-b"]');
  await expect(row.locator("[data-server-terminal-state]")).toHaveText(
    "接続中",
  );

  const enrollment = win.locator("[data-server-enrollment]");
  await enrollment.locator("[data-server-issue-code]").click();
  await expect(enrollment.locator("[data-server-code]")).toHaveText(
    "ABCD-EFGH-JKLM",
  );
  await expect(enrollment.locator("[data-server-code-expiry]")).toContainText(
    "10 分",
  );
  await expect(enrollment.locator("[data-server-issue-code]")).toHaveText(
    "符号を出し直す",
  );

  await row.locator("[data-server-revoke]").click();
  const confirm = list.locator("[data-server-revoke-confirm]");
  await expect(confirm).toContainText("「B 端末」を失効させます");
  expect((await calls(page)).map(([c]) => c)).not.toContain(
    "server_terminal_revoke",
  );
  await confirm.locator("[data-server-revoke-yes]").click();
  await expect(row.locator("[data-server-terminal-state]")).toContainText(
    "失効（",
  );
  await expect(row.locator("[data-server-revoke]")).toHaveCount(0);
  expect(await calls(page)).toContainEqual([
    "server_terminal_revoke",
    { id: "t-b" },
  ]);

  // The code is not kept on screen once the window is closed.
  await page.keyboard.press("Escape");
  await page.locator(".app-header [data-server-entry]").click();
  await expect(win.locator("[data-server-code]")).toHaveCount(0);
});

test("a shared terminal registers, and the header follows the link without the window open (#486 owner)", async ({
  page,
}) => {
  await mockHost(page, shared("not_registered"));
  const entry = page.locator(".app-header [data-server-entry]");
  await expect(entry).toHaveText("server: 未接続");
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  // A shared terminal has no list of its own.
  await expect(win.locator("[data-server-terminals]")).toHaveCount(0);
  const form = win.locator("[data-server-register]");

  await form.locator("[data-server-register-code]").fill("abcd efgh jklm");
  await form.locator("[data-server-register-submit]").click();
  await expect(form.locator("[data-server-register-issue]")).toContainText(
    "名前",
  );
  expect(await calls(page)).toEqual([]);

  // A timed-out request is not reported as "not registered" (#486 owner).
  await page.evaluate(() => {
    (window as any).__serverHost.registerError = {
      code: "unreachable",
      message: "timed out",
    };
  });
  await form.locator("[data-server-register-name]").fill("B 端末");
  await form.locator("[data-server-register-submit]").click();
  await expect(form.locator("[data-server-register-issue]")).toContainText(
    "登録が済み",
  );
  // Not by the name alone (#487 owner).
  await expect(form.locator("[data-server-register-issue]")).toContainText(
    "それだけで失効させないでください",
  );

  await page.evaluate(() => {
    (window as any).__serverHost.registerError = null;
  });
  await form.locator("[data-server-register-submit]").click();
  await expect(win.locator("[data-server-registered]")).toContainText(
    "登録しました",
  );
  // The form closes once registered (#487 owner).
  await expect(form).toHaveCount(0);
  // Revoked while the window is still open: the success is dropped and the
  // form comes back (#487 Codex).
  await hostChanges(
    page,
    `host.status = { ...${JSON.stringify(shared("unknown_terminal"))}, terminalId: "0190a0b0-0000-7000-8000-0000000000bb" };`,
  );
  await expect(win.locator("[data-server-registered]")).toHaveCount(0);
  await expect(form).toBeVisible();
  await hostChanges(
    page,
    `host.status = ${JSON.stringify(shared("not_registered"))};`,
  );
  expect(await calls(page)).toContainEqual([
    "server_register",
    { code: "abcd efgh jklm", name: "B 端末" },
  ]);
  await page.keyboard.press("Escape");

  // Connected, revoked: the header follows each change while closed.
  await hostChanges(
    page,
    `host.status = { mode: "shared", state: "connected", target: ${JSON.stringify(sharedTarget)}, terminalId: "t-b", server: ${JSON.stringify(embedded.server)} };`,
  );
  await expect(entry).toHaveText("server: 接続中（127.0.0.1:8731）");
  await hostChanges(
    page,
    `host.status = ${JSON.stringify(shared("unknown_terminal"))};`,
  );
  await expect(entry).toHaveText("server: 未接続");
  await entry.click();
  await expect(win.locator("[data-server-reason]")).toContainText("失効");
  await expect(win.locator("[data-server-register]")).toBeVisible();
});
