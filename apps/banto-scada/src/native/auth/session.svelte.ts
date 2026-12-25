/**
 * The desktop auth state the header shows (host-gate design §6, §9 step
 * 4-3-3-2): the phase from `auth_phase` and the session from
 * `auth_resolve`, both read from the backend - never a browser-stored
 * value. Every action re-reads both afterwards, since a refusal (a failed
 * move to operation, a reset of one's own password) can change either.
 */
import { isStaleAnswerError, type Identity } from "@banto/admin-core";
import {
  describeError,
  isRole,
  type AuthPhase,
  type NativeAuthClient,
  type Role,
} from "./client";
import type { TagOperatorAuth } from "../../lib/tagout";

export interface SessionInfo {
  identity: Identity;
  role: Role | undefined;
  /** `local` is the synthetic session of the auth-disabled mode. */
  kind: string | undefined;
}

export type AuthView =
  | { status: "loading" }
  /** The auth did not start, or its state could not be read. */
  | { status: "unavailable"; message: string }
  | { status: "ready"; phase: AuthPhase; session: SessionInfo | null };

/** The outcome of an action, for the form that started it. */
export interface ActionResult {
  ok: boolean;
  message?: string;
}

/** A resolve answered while the slot moved is retried this many times. */
const RESOLVE_ATTEMPTS = 4;

export function canManageUsers(view: AuthView): boolean {
  return (
    view.status === "ready" &&
    !view.phase.sharedIdentity &&
    view.session?.role === "admin"
  );
}

/**
 * Whether the session may change the Hub (its endpoint, its read key, what
 * operation reads and writes with) and the server's settings: an Admin,
 * login-free in initial setup. The host decides at each command; this only
 * chooses what the window offers.
 */
export function canChangeSettings(view: AuthView): boolean {
  return (
    view.status === "ready" &&
    view.phase.phase !== "transitioning" &&
    view.session?.role === "admin"
  );
}

/**
 * Banto's escape hatch: while the auth-disabled mode is on, the settings
 * are open to any role, so a lowered synthetic role can be raised again.
 */
export function canEditSettings(view: AuthView): boolean {
  return (
    view.status === "ready" &&
    !view.phase.sharedIdentity &&
    (view.session?.role === "admin" || view.phase.authDisabled)
  );
}

/**
 * Whether the move to operation is offered (design §6). It can be pressed
 * only with an administrator account ({@link needsAdminAccount}).
 */
export function canTransition(view: AuthView): boolean {
  if (view.status !== "ready") return false;
  if (view.phase.phase === "transitioning") return true;
  return (
    view.phase.phase === "initializing" &&
    view.phase.authDisabled &&
    view.session?.kind === "local" &&
    view.session.role === "admin"
  );
}

/**
 * Banto v8.0.0: leaving the login-free mode needs an administrator account
 * that can log in. Until one is made in user management, the move is shown
 * but cannot be pressed.
 */
export function needsAdminAccount(view: AuthView): boolean {
  return view.status === "ready" && !view.phase.hasAdmin;
}

/** Signed-out monitoring can select a registered terminal viewer. A known
 * account without permission must not be prompted for someone else's login. */
export function canRequestScadaAck(view: AuthView): boolean {
  if (view.status !== "ready") return false;
  const s = view.session;
  if (!s) return true;
  return (
    s.role === "admin" ||
    s.role === "editor" ||
    (s.role === "viewer" &&
      "alarmAck" in s.identity &&
      s.identity.alarmAck === true)
  );
}
export function scadaAckGeneration(view: AuthView): number | undefined {
  if (view.status !== "ready" || !view.session) return;
  const identity = view.session.identity;
  if (
    "ackGeneration" in identity &&
    typeof identity.ackGeneration === "number" &&
    Number.isSafeInteger(identity.ackGeneration)
  )
    return identity.ackGeneration;
}
/**
 * Who is looking, by that very login: it changes with the account, a new
 * login, the role and the permission to acknowledge. What was read or chosen
 * for one of them is not shown to another.
 */
export function viewerKey(view: AuthView): string {
  if (view.status !== "ready") return view.status;
  const s = view.session;
  if (!s) return "signed-out";
  const identity = s.identity as unknown as Record<string, unknown>;
  return JSON.stringify([
    s.kind ?? null,
    s.role ?? null,
    ...[
      "id",
      "operatorKey",
      "loginGeneration",
      "ackGeneration",
      "alarmAck",
    ].map((key) => identity[key] ?? null),
  ]);
}

/**
 * The logged-in person whose display language applies (project-localization
 * §4) and that very login, or `undefined`: nobody, or the login-free mode,
 * which is no person.
 */
export function languagePerson(
  view: AuthView,
): { operator: string; generation: number } | undefined {
  if (view.status !== "ready" || view.session?.kind !== "account") return;
  const identity = view.session.identity;
  return "operatorKey" in identity &&
    typeof identity.operatorKey === "string" &&
    identity.operatorKey &&
    "loginGeneration" in identity &&
    typeof identity.loginGeneration === "number" &&
    Number.isSafeInteger(identity.loginGeneration)
    ? { operator: identity.operatorKey, generation: identity.loginGeneration }
    : undefined;
}
/**
 * The auth state the tag dialog needs (tagout-operator-identity §7): the
 * phase, and the user with the host's `may_operate` answer (`mayOperate` of
 * `auth_resolve`, the one rule of the writes and the tags).
 */
export function tagOperatorAuth(view: AuthView): TagOperatorAuth {
  if (view.status !== "ready") return { status: view.status };
  const s = view.session;
  if (!s) return { status: "ready", phase: view.phase.phase, session: null };
  const identity = s.identity as typeof s.identity & {
    mayOperate?: unknown;
    operatorKey?: unknown;
  };
  return {
    status: "ready",
    phase: view.phase.phase,
    session: {
      kind: s.kind,
      id: identity.id,
      name: identity.name,
      ...(typeof identity.mayOperate === "boolean"
        ? { mayOperate: identity.mayOperate }
        : {}),
      ...(typeof identity.operatorKey === "string" && identity.operatorKey
        ? { operatorKey: identity.operatorKey }
        : {}),
    },
  };
}

export class AuthSession {
  view: AuthView = $state({ status: "loading" });
  #client: NativeAuthClient;
  #generation = 0;
  #unsubscribe: (() => void) | undefined;

  constructor(client: NativeAuthClient) {
    this.#client = client;
  }

  get client(): NativeAuthClient {
    return this.#client;
  }

  /** Re-read on every credential change the provider observes. */
  start(): () => void {
    this.#unsubscribe ??= this.#client.provider.onCredentialChanged(() => {
      void this.refresh();
    });
    void this.refresh();
    return () => {
      this.#unsubscribe?.();
      this.#unsubscribe = undefined;
      this.#generation++;
    };
  }

  /** Read the phase and the session; a newer read wins over an older one. */
  async refresh(): Promise<void> {
    const generation = ++this.#generation;
    let next: AuthView;
    try {
      const phase = await this.#client.phase();
      next = { status: "ready", phase, session: await this.#resolve() };
    } catch (error) {
      next = { status: "unavailable", message: describeError(error).message };
    }
    if (generation === this.#generation) this.view = next;
  }

  async #resolve(): Promise<SessionInfo | null> {
    for (let attempt = 1; ; attempt++) {
      try {
        const answer = await this.#client.provider.resolve();
        if (answer.status === "none") return null;
        return {
          identity: answer.identity,
          role: isRole(answer.identity.role) ? answer.identity.role : undefined,
          kind: answer.kind,
        };
      } catch (error) {
        if (!isStaleAnswerError(error) || attempt >= RESOLVE_ATTEMPTS)
          throw error;
      }
    }
  }

  async #act(action: () => Promise<ActionResult>): Promise<ActionResult> {
    let result: ActionResult;
    try {
      result = await action();
    } catch (error) {
      result = { ok: false, message: describeError(error).message };
    }
    await this.refresh();
    return result;
  }

  login(username: string, password: string): Promise<ActionResult> {
    return this.#act(async () => {
      const result = await this.#client.provider.login({ username, password });
      if (result.success) return { ok: true };
      return {
        ok: false,
        message: result.superseded
          ? "別の操作でログイン状態が変わりました。状態を確認してください。"
          : (result.error ?? "ログインできませんでした。"),
      };
    });
  }

  logout(): Promise<ActionResult> {
    return this.#act(async () => {
      await this.#client.provider.logout();
      return { ok: true };
    });
  }

  changePassword(current: string, next: string): Promise<ActionResult> {
    return this.#act(async () => {
      const result = await this.#client.provider.changePassword!(current, next);
      return result.success
        ? { ok: true, message: "パスワードを変更しました。" }
        : {
            ok: false,
            message: result.error ?? "パスワードを変更できません。",
          };
    });
  }

  /** `auth_transition_to_operational` (design §6), also its re-run. */
  transitionToOperational(
    username: string,
    password: string,
  ): Promise<ActionResult> {
    return this.#act(async () => {
      const result = await this.#client.transitionToOperational(
        username,
        password,
      );
      return {
        ok: true,
        message: result.signedIn
          ? "運用へ移行しました。管理者としてログインしています。"
          : "運用へ移行しました。ログインしてください。",
      };
    });
  }
}
