import { expect, test, type Page } from "@playwright/test";
import { FIREWALL_INFO, missingStatus } from "./helpers/firewall";

/**
 * 段階 3 A4 (terminal connection design §5.4.5, §5.4.7): a shared terminal
 * asks a found server for a pairing, against a mock host with the wire
 * shapes of `pairing_client.rs` (`PairingView`) and the Tauri commands
 * `server_pairing_*`. The number is shown only once both screens can show
 * it; 一致 and 中止 carry the `attempt` of the pairing shown.
 */
const SERVICE_ID = "0190a0b0-0000-7000-8000-00000000abcd";
const TERMINAL_ID = "0190a0b0-0000-7000-8000-0000000012ef";
const URL_A = "https://192.0.2.7:8740";

async function mockHost(page: Page) {
  await page.addInitScript(
    ({ serviceId, url, firewall }) => {
      const numbers = ["012345", "678901", "246802", "135791", "864200"];
      const host: any = {
        firewall,
        /** "setup": development; otherwise operation as that role. */
        role: "setup",
        mode: "shared",
        state: "disconnected",
        /** Refuses the next save or pairing start with this reason. */
        refusal: null as string | null,
        stored: { setting: { mode: "shared", url: "", serviceId: "" } },
        attempts: 0,
        pairing: null as any,
        unfinished: undefined as string | undefined,
        startError: null as any,
        starts: [] as any[],
        confirms: [] as number[],
        cancels: [] as number[],
        stateReads: 0,
        sets: [] as any[],
        /** Hold the next read / confirm / cancel until released. */
        holdState: false,
        holdConfirm: false,
        holdCancel: false,
        held: {} as Record<string, () => void>,
        /** Runs when the next cancel is handled, before its answer. */
        beforeCancel: null as null | (() => void),
      };
      const copy = () => (host.pairing ? { ...host.pairing } : undefined);
      const hold = (key: string, answer: () => unknown) =>
        new Promise((resolve, reject) => {
          host[key] = false;
          host.held[key] = () => {
            try {
              resolve(answer());
            } catch (error) {
              reject(error);
            }
          };
        });
      const confirm = (attempt: number) => {
        if (!host.pairing || host.pairing.attempt !== attempt)
          throw { code: "pairing_unknown", message: "replaced" };
        host.pairing.phase = "confirmed";
        return copy();
      };
      const cancel = (attempt: number) => {
        if (host.pairing && host.pairing.attempt !== attempt)
          throw { code: "pairing_unknown", message: "replaced" };
        // A read under way that stores the registration takes the lock
        // first (`TerminalPairings::state` before `cancel`, #532 P2).
        if (host.beforeCancel) {
          host.beforeCancel();
          host.beforeCancel = null;
        }
        const ended =
          host.pairing?.phase === "registered"
            ? { outcome: "registered", ...host.pairing }
            : { outcome: "cancelled" };
        host.pairing = null;
        return ended;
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
              case "auth_phase":
                return {
                  phase: host.role === "setup" ? "initializing" : "operational",
                  authDisabled: host.role === "setup",
                  hasAdmin: host.role !== "setup",
                };
              case "auth_resolve":
                return {
                  identity:
                    host.role === "nobody"
                      ? null
                      : {
                          id: "tester",
                          name: "tester",
                          role: host.role === "setup" ? "admin" : host.role,
                        },
                  kind: host.role === "setup" ? "local" : "account",
                  checked: 1,
                  current: 1,
                  stale: false,
                };
              case "server_status":
                return {
                  mode: host.mode,
                  state: host.state,
                  reason: "not_registered",
                  message: "not registered",
                };
              case "server_connection_get":
                return host.stored;
              case "server_connection_set": {
                // `PairingStorage::save_setting`: refused when the stored
                // setting is not the one the draft was read from (#532 Codex).
                host.sets.push(args);
                if (host.refusal) throw host.refusal;
                const now = host.stored.setting?.terminalId ?? null;
                if ((args?.expectedTerminalId ?? null) !== now)
                  throw { code: "saved_setting_changed", message: "changed" };
                host.stored = { setting: args?.setting };
                return null;
              }
              case "server_discover_start":
              case "server_discover_list":
                return {
                  session: 1,
                  state: "browsing",
                  interfaces: 1,
                  candidates: [
                    {
                      instance: `scada-server-${serviceId.slice(-8)}._scada-server._tcp.local.`,
                      name: "SRV-A",
                      serviceId,
                      version: "0.37.0",
                      proto: "1",
                      supported: true,
                      port: 8740,
                      addresses: ["192.0.2.7"],
                      url,
                      duplicate: false,
                    },
                  ],
                };
              case "server_discover_stop":
                return null;
              case "server_firewall_info":
                return host.firewall.info;
              case "server_firewall_status":
                return host.firewall.status;
              case "server_pairing_start": {
                host.starts.push(args);
                if (host.refusal) throw host.refusal;
                if (host.startError) throw host.startError;
                host.attempts += 1;
                host.pairing = {
                  attempt: host.attempts,
                  phase: "comparing",
                  number: numbers[(host.attempts - 1) % numbers.length],
                  serverName: "SRV-A",
                  serviceShort: serviceId.slice(-8),
                  serverState: "awaiting_reveal",
                  secondsLeft: 120,
                };
                return copy();
              }
              case "server_pairing_state": {
                host.stateReads += 1;
                // The answer as it is when read (a held read answers late
                // with what it read).
                const snapshot = {
                  pairing: copy(),
                  unfinished: host.unfinished,
                };
                if (host.holdState) return hold("holdState", () => snapshot);
                return snapshot;
              }
              case "server_pairing_confirm":
                host.confirms.push(args?.attempt);
                if (host.holdConfirm)
                  return hold("holdConfirm", () => confirm(args?.attempt));
                return confirm(args?.attempt);
              case "server_pairing_cancel":
                host.cancels.push(args?.attempt);
                if (host.holdCancel)
                  return hold("holdCancel", () => cancel(args?.attempt));
                return cancel(args?.attempt);
            }
            throw new Error(`Unexpected command: ${command}`);
          },
        },
      });
    },
    {
      serviceId: SERVICE_ID,
      url: URL_A,
      firewall: { info: FIREWALL_INFO, status: missingStatus() },
    },
  );
}

/** Runs `body` with `host` (the mock) bound, in the page. */
const onHost = (page: Page, body: string) =>
  page.evaluate((body) => {
    new Function("host", body)((window as any).__serverHost);
  }, body);

const hostValue = <T>(page: Page, key: string) =>
  page.evaluate((key) => (window as any).__serverHost[key] as T, key);

async function openRequest(page: Page, setup = "") {
  await page.goto("/");
  if (setup) await onHost(page, setup);
  await page.locator(".app-header [data-server-entry]").click();
  const win = page.locator("[data-server-status-window]");
  const request = win.locator("[data-pairing-request]");
  await expect(request).toBeVisible();
  return { win, request };
}

async function startFromCandidate(page: Page) {
  const { win, request } = await openRequest(page);
  await win.locator("[data-server-candidate-choose]").first().click();
  await expect(win.locator("[data-server-url]")).toHaveValue(URL_A);
  await request.locator("[data-pairing-request-name]").fill("2 号機");
  await request.locator("[data-pairing-request-start]").click();
  const view = request.locator("[data-pairing-request-view]");
  await expect(view).toBeVisible();
  return { win, request, view };
}

/** The server revealed: both screens can show the number. */
const reveal = (page: Page) =>
  onHost(page, `host.pairing.serverState = "awaiting_approval";`);

test("a found server is asked, the number is compared only once both screens show it, and the registration fills the setting (段階 3 A4)", async ({
  page,
}) => {
  await mockHost(page);
  const { win, request, view } = await startFromCandidate(page);
  expect(await hostValue(page, "starts")).toEqual([
    { url: URL_A, name: "2 号機" },
  ]);
  await expect(view.locator("[data-pairing-request-server]")).toHaveText(
    "SRV-A",
  );
  await expect(view.locator("[data-pairing-request-service]")).toHaveText(
    "0000abcd",
  );
  // The server cannot show the number yet: neither the number nor 一致.
  await expect(view).toHaveAttribute("data-stage", "revealing");
  await expect(view.locator("[data-pairing-request-state]")).toContainText(
    "まだ見比べられません",
  );
  await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);
  await expect(view.locator("[data-pairing-request-question]")).toHaveCount(0);
  await expect(view.locator("[data-pairing-request-confirm]")).toHaveCount(0);
  await expect(view.locator("[data-pairing-request-left]")).toContainText(
    /残り [12]:\d\d/,
  );
  await expect(view.locator("[data-pairing-request-server-state]")).toHaveText(
    "server: 番号の準備中",
  );

  await reveal(page);
  await expect(view).toHaveAttribute("data-stage", "comparing");
  await expect(view.locator("[data-pairing-request-number]")).toHaveText(
    "012 345",
  );
  await expect(view.locator("[data-pairing-request-question]")).toHaveText(
    "server の画面の番号と同じですか",
  );
  // 中止 is focused: Enter does not confirm without comparing.
  await expect(view.locator("[data-pairing-request-cancel]")).toBeFocused();

  // The server's approval is shown small; it does not urge 一致.
  await onHost(page, `host.pairing.serverState = "approved";`);
  await expect(view.locator("[data-pairing-request-server-state]")).toHaveText(
    "server: 承認済み",
  );
  await expect(view.locator("[data-pairing-request-state]")).toHaveText(
    "server の画面に同じ番号が出ているか確かめてください。",
  );

  await view.locator("[data-pairing-request-confirm]").click();
  expect(await hostValue(page, "confirms")).toEqual([1]);
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  await expect(view.locator("[data-pairing-request-state]")).toHaveText(
    "server の承認を待っています。",
  );
  await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);

  // Registered and stored: the setting is read again with the terminal id.
  await onHost(
    page,
    `host.stored = { setting: { mode: "shared", url: "${URL_A}", serviceId: "${SERVICE_ID}", certificateFingerprint: "${"AB:".repeat(31)}AB", terminalId: "${TERMINAL_ID}" } };
     Object.assign(host.pairing, { phase: "registered", serverState: "registered", secondsLeft: 0, terminalId: "${TERMINAL_ID}" });`,
  );
  await expect(view).toHaveAttribute("data-stage", "registered");
  await expect(view.locator("[data-pairing-request-state]")).toHaveText(
    "登録しました（端末の id 000012ef）。アプリを起動し直すと接続します。",
  );
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  // 段階 3 A5: the received pair is shown, not typed.
  await expect(win.locator("[data-server-setting-service-id]")).toHaveText(
    SERVICE_ID,
  );
  await expect(win.locator("[data-server-setting-fingerprint]")).toHaveText(
    `${"AB:".repeat(31)}AB`,
  );
  await expect(win.locator("[data-server-service-id-input]")).toHaveCount(0);
  await expect(win.locator("[data-server-fingerprint-input]")).toHaveCount(0);
  await expect(view.locator("[data-pairing-request-cancel]")).toHaveCount(0);
  // An ended pairing is not read again.
  const reads = await hostValue<number>(page, "stateReads");
  await page.waitForTimeout(1500);
  expect(await hostValue<number>(page, "stateReads")).toBe(reads);
  await expect(request.locator("[data-pairing-request-start]")).toHaveText(
    "申し込み直す",
  );
});

const OLD_TERMINAL_ID = "0190a0b0-0000-7000-8000-0000000000aa";
const FINGERPRINT = `${"AB:".repeat(31)}AB`;
const storedWith = (terminalId: string) =>
  `host.stored = { setting: { mode: "shared", url: "${URL_A}", serviceId: "${SERVICE_ID}", certificateFingerprint: "${FINGERPRINT}", terminalId: "${terminalId}" } };`;

test("the setting is not saved by hand while a pairing goes on, and an old draft never overwrites the registration (#532 Codex)", async ({
  page,
}) => {
  await mockHost(page);
  // Registered once already: the draft is read from the old terminal.
  const { win, request } = await openRequest(page, storedWith(OLD_TERMINAL_ID));
  const save = win.locator("[data-server-save]");
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    OLD_TERMINAL_ID,
  );
  await expect(save).toBeEnabled();
  await expect(win.locator("[data-server-save-held]")).toHaveCount(0);

  await request.locator("[data-pairing-request-name]").fill("2 号機");
  await request.locator("[data-pairing-request-start]").click();
  const view = request.locator("[data-pairing-request-view]");
  await expect(view).toBeVisible();
  // While the pairing goes on: no save (nor Enter in a field), with the reason.
  await expect(save).toBeDisabled();
  await expect(win.locator("[data-server-save-held]")).toHaveText(
    "承認の申し込みの間は、接続先の変更と保存はできません。登録できるか、中止してからにしてください。",
  );
  await expect(win.locator("[data-server-mode-local]")).toBeDisabled();
  // Nor is the server changed under the pairing (#532 owner).
  await expect(win.locator("[data-server-url]")).toBeDisabled();
  for (const choose of await win
    .locator("[data-server-candidate-choose]")
    .all())
    await expect(choose).toBeDisabled();
  await win.locator("[data-server-url]").press("Enter");
  await reveal(page);
  await view.locator("[data-pairing-request-confirm]").click();
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  await expect(save).toBeDisabled();
  expect(await hostValue(page, "sets")).toEqual([]);

  // The host stores the new pair (the old key is removed).
  await onHost(
    page,
    `${storedWith(TERMINAL_ID)}
     Object.assign(host.pairing, { phase: "registered", serverState: "registered", secondsLeft: 0, terminalId: "${TERMINAL_ID}" });`,
  );
  await expect(view).toHaveAttribute("data-stage", "registered");
  // The draft is made again from the stored setting.
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  await expect(win.locator("[data-server-save-held]")).toHaveCount(0);
  await expect(save).toBeEnabled();
  await save.click();
  await expect(win.locator("[data-server-saved]")).toBeVisible();
  const sets = await hostValue<any[]>(page, "sets");
  expect(sets).toHaveLength(1);
  expect(sets[0].expectedTerminalId).toBe(TERMINAL_ID);
  expect(sets[0].setting.terminalId).toBe(TERMINAL_ID);
  expect((await hostValue<any>(page, "stored")).setting.terminalId).toBe(
    TERMINAL_ID,
  );
});

test("a save from a draft read before another registration is refused, and reading again lets it save (#532 Codex)", async ({
  page,
}) => {
  await mockHost(page);
  const { win } = await openRequest(page, storedWith(OLD_TERMINAL_ID));
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    OLD_TERMINAL_ID,
  );
  // Stored meanwhile without telling the window (as a registration that
  // was not seen on this screen).
  await onHost(page, storedWith(TERMINAL_ID));
  await win.locator("[data-server-save]").click();
  await expect(win.locator("[data-server-save-issue]")).toHaveText(
    "接続の設定が別の操作（承認の登録）で変わったため、保存しませんでした。保存した設定を読み直してから、入れ直して保存してください。",
  );
  expect((await hostValue<any>(page, "stored")).setting.terminalId).toBe(
    TERMINAL_ID,
  );
  await expect(win.locator("[data-server-saved]")).toHaveCount(0);

  await win.locator("[data-server-setting-reload]").click();
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  await expect(win.locator("[data-server-save-issue]")).toHaveCount(0);
  await expect(win.locator("[data-server-setting-reload]")).toHaveCount(0);
  await win.locator("[data-server-save]").click();
  await expect(win.locator("[data-server-saved]")).toBeVisible();
  const sets = await hostValue<any[]>(page, "sets");
  expect(sets.map((s) => s.expectedTerminalId)).toEqual([
    OLD_TERMINAL_ID,
    TERMINAL_ID,
  ]);
});

for (const [label, end, text] of [
  [
    "refused",
    `{ phase: "failed", serverState: "refused", secondsLeft: 0, error: { code: "pairing_refused", message: "x" } }`,
    "server の運用者が申し込みを拒否しました。申し込み直すと新しい番号になります。",
  ],
  [
    "timed out",
    `{ phase: "failed", serverState: "expired", secondsLeft: 0, error: { code: "pairing_expired", message: "x" } }`,
    "時間切れです（2 分）。申し込み直すと新しい番号になります。",
  ],
  [
    "a mismatch",
    `{ phase: "failed", serverState: "mismatch", secondsLeft: 0, error: { code: "pairing_mismatch", message: "x" } }`,
    "間に別の機器がある可能性があります",
  ],
  [
    "superseded on the server",
    `{ phase: "failed", serverState: "superseded", secondsLeft: 0, error: { code: "pairing_unknown", message: "x" } }`,
    "同じ接続元からの新しい申し込みに差し替わり",
  ],
  [
    "a late registration after the 2 minutes",
    `{ phase: "failed", serverState: "registered", secondsLeft: 0, terminalId: "${TERMINAL_ID}", error: { code: "pairing_expired", message: "x", terminalId: "${TERMINAL_ID}" } }`,
    "2 分を過ぎてから登録が届いたため、保存しませんでした。server で端末 000012ef を失効してから申し込み直してください。",
  ],
  [
    "a key not stored",
    `{ phase: "failed", serverState: "registered", secondsLeft: 0, terminalId: "${TERMINAL_ID}", error: { code: "storage_failed", message: "x", terminalId: "${TERMINAL_ID}" } }`,
    "server で端末 000012ef を失効してから申し込み直してください。",
  ],
] as const) {
  test(`a pairing ${label} says so, and asking again shows a new number (段階 3 A4)`, async ({
    page,
  }) => {
    await mockHost(page);
    const { request, view } = await startFromCandidate(page);
    await reveal(page);
    await expect(view.locator("[data-pairing-request-number]")).toHaveText(
      "012 345",
    );
    await onHost(page, `Object.assign(host.pairing, ${end});`);
    await expect(view).toHaveAttribute("data-stage", "failed");
    await expect(view.locator("[data-pairing-request-state]")).toContainText(
      text,
    );
    await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);
    await expect(view.locator("[data-pairing-request-confirm]")).toHaveCount(0);
    await expect(view.locator("[data-pairing-request-cancel]")).toHaveCount(0);

    await request.locator("[data-pairing-request-start]").click();
    await expect(view).toHaveAttribute("data-attempt", "2");
    await reveal(page);
    await expect(view.locator("[data-pairing-request-number]")).toHaveText(
      "678 901",
    );
  });
}

test("a start the server locks out or the clean-up blocks says so, and an unfinished registration is told (段階 3 A4)", async ({
  page,
}) => {
  await mockHost(page);
  const { win, request } = await openRequest(
    page,
    `host.unfinished = "${TERMINAL_ID}";
     host.startError = { code: "pairing_locked", message: "x", retryAfterSecs: 280 };`,
  );
  await expect(request.locator("[data-pairing-request-unfinished]")).toHaveText(
    "前回の登録は完了していません。server で端末 000012ef を失効してください。",
  );
  await win.locator("[data-server-url]").fill(URL_A);
  await request.locator("[data-pairing-request-name]").fill("B");
  await request.locator("[data-pairing-request-start]").click();
  await expect(request.locator("[data-pairing-request-issue]")).toContainText(
    "少しの間受け付けません（あと約 280 秒）",
  );
  await onHost(
    page,
    `host.startError = { code: "pairing_cleanup_pending", message: "x" };`,
  );
  await request.locator("[data-pairing-request-start]").click();
  await expect(request.locator("[data-pairing-request-issue]")).toHaveText(
    "前回の登録の片付けが済んでいません。もう一度試すか、アプリを起動し直してください。",
  );
  await expect(request.locator("[data-pairing-request-view]")).toHaveCount(0);
});

test("中止 ends the pairing shown, by its attempt (段階 3 A4)", async ({
  page,
}) => {
  await mockHost(page);
  const { request, view } = await startFromCandidate(page);
  await reveal(page);
  await view.locator("[data-pairing-request-cancel]").click();
  await expect(request.locator("[data-pairing-request-cancelled]")).toHaveText(
    "中止しました。申し込み直すと新しい番号になります。",
  );
  await expect(view).toHaveCount(0);
  expect(await hostValue(page, "cancels")).toEqual([1]);
  expect(await hostValue(page, "confirms")).toEqual([]);
});

/** The read under way stores the registration before the cancel (#532 P2). */
const STORE_BEFORE_CANCEL = `host.beforeCancel = () => {
  host.stored = { setting: { mode: "shared", url: "${URL_A}", serviceId: "${SERVICE_ID}", terminalId: "${TERMINAL_ID}" } };
  Object.assign(host.pairing, { phase: "registered", serverState: "registered", secondsLeft: 0, terminalId: "${TERMINAL_ID}" });
};`;

test("中止 after a read stored the registration shows it registered and reads the setting again (#532 P2)", async ({
  page,
}) => {
  await mockHost(page);
  const { win, request, view } = await startFromCandidate(page);
  await reveal(page);
  await view.locator("[data-pairing-request-confirm]").click();
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  // A read is under way (held) when 中止 is pressed; it stores first.
  await onHost(page, `host.holdState = true; ${STORE_BEFORE_CANCEL}`);
  await expect
    .poll(() =>
      page.evaluate(() => !!(window as any).__serverHost.held.holdState),
    )
    .toBe(true);
  await view.locator("[data-pairing-request-cancel]").click();
  await expect(view).toHaveAttribute("data-stage", "registered");
  await expect(view.locator("[data-pairing-request-state]")).toHaveText(
    "登録しました（端末の id 000012ef）。アプリを起動し直すと接続します。",
  );
  await expect(request.locator("[data-pairing-request-cancelled]")).toHaveCount(
    0,
  );
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  expect(await hostValue(page, "cancels")).toEqual([1]);
  // The held read answers late with what it read before: not taken over.
  await page.evaluate(() => (window as any).__serverHost.held.holdState());
  await page.waitForTimeout(300);
  await expect(view).toHaveAttribute("data-stage", "registered");
});

test("closing after a read stored the registration shows the stored setting in the reopened window (#532 P2)", async ({
  page,
}) => {
  await mockHost(page);
  const { win, view } = await startFromCandidate(page);
  await reveal(page);
  await view.locator("[data-pairing-request-confirm]").click();
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  // The cancel of closing is handled after the reopened window read the
  // setting; the read before it stored the registration.
  await onHost(page, `host.holdCancel = true; ${STORE_BEFORE_CANCEL}`);
  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await page.locator(".app-header [data-server-entry]").click();
  const request = win.locator("[data-pairing-request]");
  await expect(request).toBeVisible();
  await expect(win.locator("[data-server-setting-terminal]")).toHaveCount(0);
  await page.evaluate(() => (window as any).__serverHost.held.holdCancel());
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  // The answer from before closing is not written on the reopened screen.
  await expect(request.locator("[data-pairing-request-view]")).toHaveCount(0);
  await expect(request.locator("[data-pairing-request-cancelled]")).toHaveCount(
    0,
  );
  expect(await hostValue(page, "cancels")).toEqual([1]);
});

test("closing while 中止 waits shares its answer and shows the stored setting in the reopened window (#532 owner)", async ({
  page,
}) => {
  await mockHost(page);
  const { win, view } = await startFromCandidate(page);
  await reveal(page);
  await view.locator("[data-pairing-request-confirm]").click();
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  // 中止 is pressed and its answer held; a read stores the registration first.
  await onHost(page, `host.holdCancel = true; ${STORE_BEFORE_CANCEL}`);
  await view.locator("[data-pairing-request-cancel]").click();
  await expect
    .poll(() =>
      page.evaluate(() => !!(window as any).__serverHost.held.holdCancel),
    )
    .toBe(true);
  // The window closes before 中止 answers: no second 中止 is sent.
  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await page.locator(".app-header [data-server-entry]").click();
  const request = win.locator("[data-pairing-request]");
  await expect(request).toBeVisible();
  await expect(win.locator("[data-server-setting-terminal]")).toHaveCount(0);
  await page.evaluate(() => (window as any).__serverHost.held.holdCancel());
  await expect(win.locator("[data-server-setting-terminal]")).toContainText(
    TERMINAL_ID,
  );
  await expect(request.locator("[data-pairing-request-view]")).toHaveCount(0);
  await expect(request.locator("[data-pairing-request-cancelled]")).toHaveCount(
    0,
  );
  expect(await hostValue(page, "cancels")).toEqual([1]);
});

for (const action of ["confirm", "cancel"] as const) {
  test(`a ${action} of a replaced pairing changes nothing of the new one (段階 3 A4)`, async ({
    page,
  }) => {
    await mockHost(page);
    const { view } = await startFromCandidate(page);
    await reveal(page);
    await expect(view.locator("[data-pairing-request-number]")).toHaveText(
      "012 345",
    );
    // Another pairing replaces the shown one while no read has answered yet
    // (set directly: a read must not see it first).
    await onHost(
      page,
      `host.holdState = true;
       host.pairing = { ...host.pairing, attempt: 2, number: "999999" };
       host.attempts = 2;`,
    );
    // A read of the new pairing is in flight (it answers after the click).
    await expect
      .poll(() =>
        page.evaluate(() => !!(window as any).__serverHost.held.holdState),
      )
      .toBe(true);
    await view
      .locator(
        action === "confirm"
          ? "[data-pairing-request-confirm]"
          : "[data-pairing-request-cancel]",
      )
      .click();
    await expect(view).toHaveAttribute("data-stage", "replaced");
    await expect(view.locator("[data-pairing-request-replaced]")).toContainText(
      "差し替わりました",
    );
    await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);
    expect(
      await hostValue(page, action === "confirm" ? "confirms" : "cancels"),
    ).toEqual([1]);
    const pairing = await hostValue<any>(page, "pairing");
    expect(pairing).toMatchObject({ attempt: 2, phase: "comparing" });
    // The held read answers late with the new pairing: still not taken over.
    await page.evaluate(() => (window as any).__serverHost.held.holdState());
    await page.waitForTimeout(300);
    await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);
    await expect(view).toHaveAttribute("data-attempt", "1");
  });
}

test("an older read does not overwrite the answer of 一致 (段階 3 A4)", async ({
  page,
}) => {
  await mockHost(page);
  const { view } = await startFromCandidate(page);
  await reveal(page);
  await expect(view.locator("[data-pairing-request-number]")).toHaveText(
    "012 345",
  );
  // A read is held with the state before 一致 ...
  await onHost(page, `host.holdState = true;`);
  await expect
    .poll(() =>
      page.evaluate(() => !!(window as any).__serverHost.held.holdState),
    )
    .toBe(true);
  // ... 一致 answers first ...
  await view.locator("[data-pairing-request-confirm]").click();
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  // ... and the older read answers after it.
  await page.evaluate(() => (window as any).__serverHost.held.holdState());
  await page.waitForTimeout(300);
  await expect(view).toHaveAttribute("data-stage", "confirmed");
  await expect(view.locator("[data-pairing-request-number]")).toHaveCount(0);
});

for (const action of ["confirm", "cancel"] as const) {
  test(`a ${action} begun before the window closed writes nothing to the reopened window (段階 3 A4)`, async ({
    page,
  }) => {
    await mockHost(page);
    const { win, view } = await startFromCandidate(page);
    await reveal(page);
    await expect(view.locator("[data-pairing-request-number]")).toHaveText(
      "012 345",
    );
    await onHost(
      page,
      action === "confirm"
        ? `host.holdConfirm = true;`
        : `host.holdCancel = true;`,
    );
    await view
      .locator(
        action === "confirm"
          ? "[data-pairing-request-confirm]"
          : "[data-pairing-request-cancel]",
      )
      .click();
    await page.keyboard.press("Escape");
    await expect(win).toHaveCount(0);
    await page.locator(".app-header [data-server-entry]").click();
    const request = win.locator("[data-pairing-request]");
    await expect(request).toBeVisible();
    await page.evaluate(
      (key) => {
        (window as any).__serverHost.held[key]();
      },
      action === "confirm" ? "holdConfirm" : "holdCancel",
    );
    await page.waitForTimeout(300);
    await expect(request.locator("[data-pairing-request-view]")).toHaveCount(0);
    await expect(
      request.locator("[data-pairing-request-cancelled]"),
    ).toHaveCount(0);
    await expect(request.locator("[data-pairing-request-issue]")).toHaveCount(
      0,
    );
    await expect(request.locator("[data-pairing-request-start]")).toBeEnabled();
    // Closing stopped the reads and cancelled the open pairing.
    const reads = await hostValue<number>(page, "stateReads");
    await page.waitForTimeout(1500);
    expect(await hostValue<number>(page, "stateReads")).toBe(reads);
  });
}

test("an https registration is not saved to http://, and the stored setting stays (#533 owner)", async ({
  page,
}) => {
  await mockHost(page);
  const { win } = await openRequest(page, storedWith(TERMINAL_ID));
  await win.locator("[data-server-url]").fill("http://127.0.0.1:8731");
  await win.locator("[data-server-save]").click();
  await expect(win.locator("[data-server-save-issue]")).toHaveText(
    "https:// で登録した接続先を http:// には替えられません（証明書の指紋が消え、手では戻せません）。今の設定はそのまま残します。別の接続方式で使うときは「承認で登録する」で登録し直してください。",
  );
  await expect(win.locator("[data-server-saved]")).toHaveCount(0);
  expect(await hostValue(page, "sets")).toEqual([]);
  const stored = (await hostValue<any>(page, "stored")).setting;
  expect(stored.url).toBe(URL_A);
  expect(stored.certificateFingerprint).toBe(FINGERPRINT);
});

/** Opens the window in operation as `role`, with a stored registration. */
async function openInOperation(page: Page, role: string, more = "") {
  await page.addInitScript(
    (body) => new Function("host", body)((window as any).__serverHost),
    `host.role = ${JSON.stringify(role)}; ${storedWith(OLD_TERMINAL_ID)} ${more}`,
  );
  return openRequest(page);
}

for (const role of ["nobody", "viewer", "editor"])
  test(`in operation ${role} changes the connection only with a local Admin's name and password, each time`, async ({
    page,
  }) => {
    await mockHost(page);
    const { win, request } = await openInOperation(page, role);
    const save = win.locator("[data-server-save]");
    const start = request.locator("[data-pairing-request-start]");
    const recovery = win.locator("[data-server-recovery]");
    const user = recovery.locator("[data-server-recovery-name]");
    const password = recovery.locator("[data-server-recovery-password]");
    await expect(win.locator("[data-server-setting-admin]")).toContainText(
      "変更できるのは管理者だけです",
    );
    await expect(save).toBeDisabled();
    await expect(start).toBeDisabled();
    await expect(password).toHaveAttribute("type", "password");

    // The server answers: nothing is changed, and the password is gone.
    await user.fill("chief");
    await password.fill("secret");
    await password.press("Enter");
    expect(await hostValue(page, "sets")).toEqual([]);
    await onHost(page, `host.refusal = "recovery_server_answers";`);
    await save.click();
    await expect(win.locator("[data-server-save-issue]")).toContainText(
      "この端末の登録を受け付けています",
    );
    await expect(password).toHaveValue("");
    await expect(save).toBeDisabled();
    await onHost(page, `host.refusal = null;`);

    // A save, then a pairing, each with its own.
    await password.fill("secret");
    await save.click();
    await expect(win.locator("[data-server-saved]")).toBeVisible();
    const sets = await hostValue<any[]>(page, "sets");
    expect(sets).toHaveLength(2);
    expect(sets[1].recovery).toEqual({
      username: "chief",
      password: "secret",
    });
    await expect(start).toBeDisabled();
    await password.fill("secret");
    // Without a name nothing is asked, and the password stays.
    await start.click();
    await expect(request.locator("[data-pairing-request-issue]")).toContainText(
      "この端末の名前",
    );
    await expect(password).toHaveValue("secret");
    await request.locator("[data-pairing-request-name]").fill("2 号機");
    await start.click();
    const view = request.locator("[data-pairing-request-view]");
    await expect(view).toBeVisible();
    expect(await hostValue(page, "starts")).toEqual([
      {
        url: URL_A,
        name: "2 号機",
        recovery: { username: "chief", password: "secret" },
      },
    ]);
    await expect(password).toHaveValue("");
    // The pairing asked for goes on without another confirmation.
    await reveal(page);
    await view.locator("[data-pairing-request-confirm]").click();
    expect(await hostValue(page, "confirms")).toEqual([1]);
  });

test("in operation an Admin changes the connection without the local confirmation", async ({
  page,
}) => {
  await mockHost(page);
  const { win } = await openInOperation(page, "admin");
  await expect(win.locator("[data-server-recovery]")).toHaveCount(0);
  await expect(win.locator("[data-server-setting-admin]")).toHaveCount(0);
  await win.locator("[data-server-save]").click();
  await expect(win.locator("[data-server-saved]")).toBeVisible();
  const sets = await hostValue<any[]>(page, "sets");
  expect(sets[0].recovery).toBeUndefined();
});

test("the server's terminal shows no local confirmation", async ({ page }) => {
  await mockHost(page);
  const { win } = await openInOperation(
    page,
    "nobody",
    `host.mode = "local"; host.state = "embedded";`,
  );
  await expect(win.locator("[data-server-setting-admin]")).toBeVisible();
  await expect(win.locator("[data-server-recovery]")).toHaveCount(0);
  await expect(win.locator("[data-server-save]")).toBeDisabled();
});
