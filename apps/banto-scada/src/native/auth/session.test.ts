import { describe, expect, it } from "vitest";
import {
  AuthCommandError,
  createNativeAuthClient,
  describeError,
  EQUIPMENT_OPERATE,
  type Role,
} from "./client";
import {
  AuthSession,
  canChangeSettings,
  canEditSettings,
  canRequestScadaAck,
  canManageUsers,
  canTransition,
  languagePerson,
  needsAdminAccount,
  tagOperatorAuth,
  type AuthView,
  viewerKey,
} from "./session.svelte";

interface Account {
  id: number;
  username: string;
  password: string;
  displayName: string;
  role: Role;
  permissions?: string[];
}

/**
 * A host with the wire shapes of `scada_host::desktop_auth`: the phase, the
 * auth-disabled mode and one session slot whose `seq` advances on change.
 */
function fakeHost() {
  const host = {
    phase: "initializing" as "initializing" | "transitioning" | "operational",
    disabled: true,
    disabledRole: "admin" as Role,
    accounts: [] as Account[],
    signedIn: undefined as Account | undefined,
    seq: 1,
    unavailable: undefined as string | undefined,
    staleResolves: 0,
    refuseTransition: undefined as unknown,
    calls: [] as { cmd: string; args?: Record<string, unknown> }[],
  };
  const summary = (a: Account) => ({
    id: a.id,
    username: a.username,
    displayName: a.displayName,
    role: a.role,
    createdAt: "2026-11-09 00:00:00",
    permissions: a.permissions ?? [],
  });
  async function invoke(cmd: string, args?: Record<string, unknown>) {
    host.calls.push({ cmd, args });
    if (host.unavailable)
      throw { kind: "auth_unavailable", reason: host.unavailable };
    const a = args ?? {};
    switch (cmd) {
      case "auth_phase":
        return {
          phase: host.phase,
          authDisabled: host.disabled,
          hasAdmin: host.accounts.some((x) => x.role === "admin"),
        };
      case "auth_resolve": {
        if (host.staleResolves > 0) {
          host.staleResolves--;
          host.seq++;
          return {
            identity: null,
            kind: null,
            checked: host.seq - 1,
            current: host.seq,
            stale: true,
          };
        }
        const identity = host.disabled
          ? { id: "local", name: "ローカル", role: host.disabledRole }
          : host.signedIn && {
              id: host.signedIn.username,
              name: host.signedIn.displayName,
              role: host.signedIn.role,
            };
        return {
          identity: identity || null,
          kind: host.disabled ? "local" : identity ? "account" : null,
          checked: host.seq,
          current: host.seq,
          stale: false,
        };
      }
      case "auth_login": {
        const account = host.accounts.find(
          (x) => x.username === a.username && x.password === a.password,
        );
        if (!account || host.disabled)
          return {
            success: false,
            error: "ユーザー名またはパスワードが違います",
            superseded: false,
            seq: host.seq,
          };
        host.signedIn = account;
        return {
          success: true,
          error: null,
          superseded: false,
          seq: ++host.seq,
        };
      }
      case "auth_logout":
        host.signedIn = undefined;
        return { seq: ++host.seq };
      case "auth_change_password":
        if (host.signedIn?.password !== a.currentPassword)
          throw {
            kind: "validation",
            field_errors: [
              {
                field: "currentPassword",
                message: "現在のパスワードが違います",
              },
            ],
          };
        host.signedIn!.password = a.newPassword as string;
        return { seq: ++host.seq };
      case "auth_transition_to_operational": {
        if (host.refuseTransition) throw host.refuseTransition;
        // Banto v8.0.0: only with an administrator account, else refused
        // before anything is saved.
        const admin = host.accounts.find((x) => x.role === "admin");
        if (!admin) throw { kind: "no_admin_account" };
        if (admin.username !== a.username || admin.password !== a.password)
          throw { kind: "invalid_credentials" };
        host.disabled = false;
        host.phase = "operational";
        host.signedIn = admin;
        host.seq++;
        return { signedIn: true, seq: host.seq };
      }
      case "users_list":
        return host.accounts.map(summary);
      case "users_create": {
        // Banto's reserved name, ignoring case.
        if (String(a.username).trim().toLowerCase() === "admin")
          throw {
            kind: "validation",
            field_errors: [
              {
                field: "username",
                message: "このユーザー名は予約されているため使えません",
              },
            ],
          };
        const account = {
          id: host.accounts.length + 1,
          username: a.username as string,
          password: a.password as string,
          displayName: a.displayName as string,
          role: a.role as Role,
        };
        host.accounts.push(account);
        return summary(account);
      }
      case "users_update": {
        const account = host.accounts.find((x) => x.id === a.id);
        if (!account) throw { kind: "not_found", resource: "users", id: "x" };
        if (account === host.signedIn && a.role !== "admin")
          throw { kind: "busy" };
        account.displayName = a.displayName as string;
        account.role = a.role as Role;
        if (a.permissions !== undefined)
          account.permissions = a.permissions as string[];
        return summary(account);
      }
      case "users_reset_password": {
        const account = host.accounts.find((x) => x.id === a.id)!;
        account.password = a.newPassword as string;
        if (account === host.signedIn) {
          host.signedIn = undefined;
          host.seq++;
        }
        return null;
      }
      case "users_delete":
        host.accounts = host.accounts.filter((x) => x.id !== a.id);
        return null;
      case "auth_config_get":
        return {
          disabled: host.disabled,
          disabledRole: host.disabledRole,
          autologinEnabled: false,
          autologinUsername: null,
        };
      case "auth_config_apply":
        if (a.disabled !== host.disabled) throw { kind: "not_allowed" };
        host.disabledRole = a.disabledRole as Role;
        host.seq++;
        return {
          disabled: host.disabled,
          disabledRole: host.disabledRole,
          autologinEnabled: false,
          autologinUsername: null,
        };
    }
    throw new Error(`unexpected ${cmd}`);
  }
  const client = createNativeAuthClient(invoke);
  return { host, client, session: new AuthSession(client) };
}

describe("describeError", () => {
  it("turns every host refusal and Banto error into a message", () => {
    expect(describeError({ kind: "busy" }).message).toContain(
      "記録の変更作業が終わっていません",
    );
    expect(describeError({ kind: "not_allowed" }).kind).toBe("not_allowed");
    expect(describeError({ kind: "invalid_credentials" }).message).toBe(
      "ユーザー名またはパスワードが違います。",
    );
    expect(describeError({ kind: "not_admin" }).message).toContain("管理者");
    expect(
      describeError({ kind: "auth_unavailable", reason: "auth_db_missing" })
        .message,
    ).toContain("認証DBがありません");
    // A DB from before Banto v8.0.0: set aside with the phase, never re-made.
    expect(
      describeError({ kind: "auth_unavailable", reason: "auth_db_outdated" })
        .message,
    ).toContain("認証DBと auth-phase.json を一緒に退避");
    // Fails Banto's startup check (a direct edit): nothing is repaired.
    expect(
      describeError({ kind: "auth_unavailable", reason: "auth_db_refused" })
        .message,
    ).toContain("起動時の検査に通りません");
    expect(
      describeError({ kind: "auth_unavailable", reason: "new_reason" }).message,
    ).toContain("new_reason");
    expect(
      describeError({
        kind: "validation",
        field_errors: [{ field: "username", message: "既に使用されています" }],
      }).message,
    ).toBe("既に使用されています");
    expect(describeError({ kind: "forbidden" }).message).toContain("権限");
    expect(
      describeError({ kind: "storage", message: "disk" }).message,
    ).toContain("disk");
    expect(describeError({ kind: "unknown_kind" }).message).toContain(
      "unknown_kind",
    );
    const lost = describeError(new Error("ipc"));
    expect(lost).toBeInstanceOf(AuthCommandError);
    expect(lost.kind).toBeUndefined();
  });
});

describe("AuthSession", () => {
  it("shows the auth-disabled session of the first start and allows the move", async () => {
    const { session } = fakeHost();
    await session.refresh();
    expect(session.view).toMatchObject({
      status: "ready",
      phase: { phase: "initializing", authDisabled: true, hasAdmin: false },
      session: { kind: "local", role: "admin" },
    });
    expect(canTransition(session.view)).toBe(true);
    expect(canManageUsers(session.view)).toBe(true);
    expect(canEditSettings(session.view)).toBe(true);
  });

  it("offers a Hub change to an Admin only, login-free in initial setup", () => {
    const view = (
      phase: "initializing" | "transitioning" | "operational",
      role: Role | null,
    ): AuthView => ({
      status: "ready",
      phase: { phase, authDisabled: phase === "initializing", hasAdmin: true },
      session: role && {
        identity: { id: "x", name: "x" },
        role,
        kind: phase === "initializing" ? "local" : "account",
      },
    });
    expect(canChangeSettings(view("initializing", "admin"))).toBe(true);
    expect(canChangeSettings(view("operational", "admin"))).toBe(true);
    expect(canChangeSettings(view("operational", null))).toBe(false);
    expect(canChangeSettings(view("operational", "editor"))).toBe(false);
    expect(canChangeSettings(view("operational", "viewer"))).toBe(false);
    expect(canChangeSettings(view("transitioning", "admin"))).toBe(false);
    expect(canChangeSettings({ status: "loading" })).toBe(false);
    expect(canChangeSettings({ status: "unavailable", message: "" })).toBe(
      false,
    );
  });

  it("hands the tag dialog the phase and the host's mayOperate (tagout-operator-identity §7)", () => {
    const operational = (identity: Record<string, unknown>): AuthView => ({
      status: "ready",
      phase: { phase: "operational", authDisabled: false, hasAdmin: true },
      session: {
        identity: identity as { id: string; name: string },
        role: "viewer",
        kind: "account",
      },
    });
    expect(
      tagOperatorAuth(
        operational({
          id: "y",
          name: "山田",
          role: "viewer",
          mayOperate: true,
          operatorKey: "local:7",
        }),
      ),
    ).toEqual({
      status: "ready",
      phase: "operational",
      session: {
        kind: "account",
        id: "y",
        name: "山田",
        mayOperate: true,
        operatorKey: "local:7",
      },
    });
    // Not read: left out, so the dialog does not send.
    expect(
      tagOperatorAuth(operational({ id: "y", name: "山田", mayOperate: "x" })),
    ).toMatchObject({ session: { id: "y" } });
    // The host's key not read: left out, so the dialog does not send.
    const keyless = tagOperatorAuth(
      operational({ id: "y", name: "山田", operatorKey: 7 }),
    );
    expect(
      keyless.status === "ready" && keyless.session !== null
        ? "operatorKey" in keyless.session
        : null,
    ).toBe(false);
    expect(tagOperatorAuth(operational({ id: "y", name: "山田" })).status).toBe(
      "ready",
    );
    expect(tagOperatorAuth({ status: "unavailable", message: "x" })).toEqual({
      status: "unavailable",
    });
  });

  it("offers the move only after an administrator is made in user management", async () => {
    const { host, session } = fakeHost();
    await session.refresh();
    expect(needsAdminAccount(session.view)).toBe(true);
    const refused = await session.transitionToOperational(
      "chief",
      "secret-pass",
    );
    expect(refused).toEqual({
      ok: false,
      message: expect.stringContaining(
        "利用者管理で管理者のアカウントを作って",
      ),
    });
    expect(session.view).toMatchObject({ phase: { phase: "initializing" } });

    // `admin` is Banto's reserved name; the refusal says why.
    await expect(
      session.client.usersCreate("Admin", "secret-pass", "", "admin"),
    ).rejects.toMatchObject({
      kind: "validation",
      message: "このユーザー名は予約されているため使えません",
    });
    await session.client.usersCreate("chief", "secret-pass", "管理者", "admin");
    await session.refresh();
    expect(needsAdminAccount(session.view)).toBe(false);

    const result = await session.transitionToOperational(
      "chief",
      "secret-pass",
    );
    expect(result.ok).toBe(true);
    expect(
      host.calls.filter((c) => c.cmd === "auth_transition_to_operational")[1]
        ?.args,
    ).toEqual({ username: "chief", password: "secret-pass" });
    expect(host.calls.some((c) => c.cmd === "auth_setup")).toBe(false);
    expect(session.view).toMatchObject({
      status: "ready",
      phase: { phase: "operational", authDisabled: false, hasAdmin: true },
      session: {
        kind: "account",
        role: "admin",
        identity: { id: "chief", name: "管理者" },
      },
    });
    expect(canTransition(session.view)).toBe(false);
  });

  it("keeps the phase and shows why when the move is refused", async () => {
    const { host, session } = fakeHost();
    host.accounts.push({
      id: 1,
      username: "admin1",
      password: "pw",
      displayName: "管理者",
      role: "admin",
    });
    await session.refresh();
    host.refuseTransition = { kind: "busy" };
    const busy = await session.transitionToOperational("admin1", "pw");
    expect(busy.ok).toBe(false);
    expect(busy.message).toContain("作業を破棄するか");
    expect(session.view).toMatchObject({ phase: { phase: "initializing" } });

    // A save failure after step 1 leaves `transitioning`: the re-run is
    // offered whatever the session (design §6).
    host.refuseTransition = { kind: "save" };
    host.phase = "transitioning";
    await session.transitionToOperational("admin1", "pw");
    expect(session.view).toMatchObject({ phase: { phase: "transitioning" } });
    expect(canTransition(session.view)).toBe(true);
    host.refuseTransition = undefined;
    expect((await session.transitionToOperational("admin1", "pw")).ok).toBe(
      true,
    );
    expect(session.view).toMatchObject({ phase: { phase: "operational" } });
  });

  it("logs in, changes the password and logs out in operation", async () => {
    const { host, session } = fakeHost();
    host.phase = "operational";
    host.disabled = false;
    host.accounts.push({
      id: 1,
      username: "op",
      password: "pw-1",
      displayName: "運転員",
      role: "viewer",
    });
    await session.refresh();
    expect(session.view).toMatchObject({ status: "ready", session: null });

    const wrong = await session.login("op", "nope");
    expect(wrong).toEqual({
      ok: false,
      message: "ユーザー名またはパスワードが違います",
    });
    expect((await session.login("op", "pw-1")).ok).toBe(true);
    expect(session.view).toMatchObject({
      session: { kind: "account", role: "viewer" },
    });
    expect(canManageUsers(session.view)).toBe(false);
    expect(canEditSettings(session.view)).toBe(false);

    const refused = await session.changePassword("bad", "pw-2");
    expect(refused).toEqual({
      ok: false,
      message: "現在のパスワードが違います",
    });
    expect((await session.changePassword("pw-1", "pw-2")).ok).toBe(true);
    expect(host.accounts[0].password).toBe("pw-2");

    await session.logout();
    expect(session.view).toMatchObject({ status: "ready", session: null });
  });

  it("re-reads on a stale resolve and reports a failed start", async () => {
    const { host, session } = fakeHost();
    host.staleResolves = 2;
    await session.refresh();
    expect(session.view).toMatchObject({
      status: "ready",
      session: { kind: "local" },
    });

    host.unavailable = "in_use";
    await session.refresh();
    expect(session.view).toEqual({
      status: "unavailable",
      message:
        "認証は別のアプリが使用中です。もう一つの起動を終了してください。",
    });
  });

  it("offers the settings but not the move once the synthetic role is lowered", async () => {
    const { host, session, client } = fakeHost();
    await session.refresh();
    expect(await client.authConfigApply(true, "viewer")).toEqual({
      disabled: true,
      disabledRole: "viewer",
    });
    await session.refresh();
    expect(canTransition(session.view)).toBe(false);
    expect(canManageUsers(session.view)).toBe(false);
    expect(canEditSettings(session.view)).toBe(true);
    await expect(client.authConfigApply(false, "admin")).rejects.toMatchObject({
      kind: "not_allowed",
    });
    expect(host.disabledRole).toBe("viewer");
  });

  it("re-reads the session when the credential changes elsewhere", async () => {
    const { host, session, client } = fakeHost();
    host.phase = "operational";
    host.disabled = false;
    host.accounts.push({
      id: 1,
      username: "admin",
      password: "pw",
      displayName: "管理者",
      role: "admin",
    });
    const stop = session.start();
    await expect.poll(() => session.view.status).toBe("ready");
    await client.provider.login({ username: "admin", password: "pw" });
    await expect
      .poll(() => session.view.status === "ready" && session.view.session?.kind)
      .toBe("account");
    stop();
  });
});

describe("user management commands", () => {
  it("sends Banto's arguments and reads the summaries", async () => {
    const { host, client } = fakeHost();
    await client.usersCreate("op", "pw", "運転員", "viewer");
    expect(host.calls.at(-1)).toEqual({
      cmd: "users_create",
      args: {
        username: "op",
        password: "pw",
        displayName: "運転員",
        role: "viewer",
      },
    });
    expect(await client.usersList()).toEqual([
      {
        id: 1,
        username: "op",
        displayName: "運転員",
        role: "viewer",
        createdAt: "2026-11-09 00:00:00",
        permissions: [],
      },
    ]);
    await client.usersUpdate(1, "運転員A", "editor");
    // Without `permissions` the stored ones stay (O5).
    expect(host.calls.at(-1)?.args).toEqual({
      id: 1,
      displayName: "運転員A",
      role: "editor",
    });
    await client.usersUpdate(1, "運転員A", "editor", [EQUIPMENT_OPERATE]);
    expect(host.calls.at(-1)?.args).toEqual({
      id: 1,
      displayName: "運転員A",
      role: "editor",
      permissions: ["scada.equipment.operate"],
    });
    expect((await client.usersList())[0]?.permissions).toEqual([
      "scada.equipment.operate",
    ]);
    await client.usersResetPassword(1, "pw-2");
    expect(host.calls.at(-1)?.args).toEqual({ id: 1, newPassword: "pw-2" });
    await client.usersDelete(1);
    expect(host.calls.at(-1)?.args).toEqual({ id: 1 });
    await expect(client.usersUpdate(9, "x", "viewer")).rejects.toMatchObject({
      kind: "not_found",
    });
  });

  it("ends the own session on a reset of the own password", async () => {
    const { host, session, client } = fakeHost();
    host.phase = "operational";
    host.disabled = false;
    host.accounts.push({
      id: 1,
      username: "admin",
      password: "pw",
      displayName: "管理者",
      role: "admin",
    });
    await session.login("admin", "pw");
    await client.usersResetPassword(1, "pw-2");
    await session.refresh();
    expect(session.view).toMatchObject({ status: "ready", session: null });
  });
});

it("limits SCADA ACK prompts to eligible accounts and signed-out selection", () => {
  const phase = {
    phase: "operational" as const,
    authDisabled: false,
    hasAdmin: true,
    sharedIdentity: true,
  };
  const ready = { status: "ready" as const, phase };
  expect(canRequestScadaAck({ ...ready, session: null })).toBe(true);
  expect(canRequestScadaAck({ status: "loading" })).toBe(false);
  for (const role of ["admin", "editor", "viewer", undefined] as const) {
    for (const alarmAck of [true, false, undefined]) {
      const identity = {
        id: "user",
        name: "name",
        role: role ?? "guest",
        alarmAck,
      };
      expect(
        canRequestScadaAck({
          ...ready,
          session: { identity, role, kind: "account" },
        }),
      ).toBe(
        role === "admin" ||
          role === "editor" ||
          (role === "viewer" && alarmAck === true),
      );
    }
  }
});

it("only a logged-in account has a personal language, by its key and not its name", () => {
  const ready = {
    status: "ready",
    phase: { phase: "operational", authDisabled: false, hasAdmin: true },
  } as const;
  const session = (
    kind: string,
    operatorKey?: string,
    loginGeneration?: number,
  ) => ({
    identity: {
      id: "same",
      name: "name",
      role: "viewer",
      operatorKey,
      loginGeneration,
    },
    role: "viewer" as const,
    kind,
  });
  expect(
    languagePerson({ ...ready, session: session("account", "local:2", 7) }),
  ).toEqual({ operator: "local:2", generation: 7 });
  // Without the login the host could not refuse a late save.
  expect(
    languagePerson({ ...ready, session: session("account", "local:2") }),
  ).toBe(undefined);
  expect(languagePerson({ ...ready, session: session("account") })).toBe(
    undefined,
  );
  expect(languagePerson({ ...ready, session: session("local", "none") })).toBe(
    undefined,
  );
  expect(languagePerson({ ...ready, session: null })).toBe(undefined);
  expect(languagePerson({ status: "loading" })).toBe(undefined);
});

describe("who is looking", () => {
  const view = (identity: Record<string, unknown>, role = "admin"): AuthView =>
    ({
      status: "ready",
      phase: {},
      session: {
        identity: {
          id: "1",
          operatorKey: "a",
          loginGeneration: 1,
          ...identity,
        },
        role,
        kind: "account",
      },
    }) as unknown as AuthView;
  it("differs between accounts with the same permissions, and between logins", () => {
    const keys = [
      view({}),
      view({ id: "2", operatorKey: "b" }),
      view({ loginGeneration: 2 }),
      view({}, "viewer"),
      view({ alarmAck: true }, "viewer"),
      { status: "ready", phase: {}, session: null } as unknown as AuthView,
      { status: "loading" } as AuthView,
    ].map(viewerKey);
    expect(new Set(keys).size).toBe(keys.length);
    expect(viewerKey(view({ name: "renamed" }))).toBe(keys[0]);
  });
});
