import { describe, expect, it, vi } from "vitest";
import {
  alarmAckStep,
  alarmErrorCode,
  alarmLoginErrorText,
  alarmServerAckRefusalText,
  alarmSessionPort,
  alarmSessionText,
  serverAckResultOf,
  type AlarmServerSession,
} from "./alarm-server-session";
import { alarmAckResultText } from "./alarm-list";
import { serverAlarmFeed, type ServerAlarmSnapshot } from "./server-alarm-feed";

const SESSION: AlarmServerSession = {
  username: "op",
  canAck: true,
  canDefine: false,
  connectionId: "c1",
  generation: 3,
};

/** 接続 `connectionId` の写し（条件なし）。 */
function snapshotOf(connectionId: string): ServerAlarmSnapshot {
  return {
    source: "alarmServer",
    status: {
      instanceId: "i",
      mirrorGeneration: 1,
      connectionId,
      state: "live",
      hasMirror: true,
      current: true,
      lastReceivedMs: 1,
      reason: null,
      alarmSource: "alarmServer",
    },
    connected: true,
    current: true,
    awaiting: null,
    error: null,
    mirror: {
      session: { id: "s", generation: 1 },
      seq: 0,
      hubId: "hub",
      engine: { state: "running" },
      applied: null,
      conditions: [],
    },
    buzzer: "quiet",
    buzzerSound: null,
  };
}

const ITEMS = [
  { conditionId: "a1", occurrence: "o1", recurrence: 2 },
  { conditionId: "a2", occurrence: "o2", recurrence: 1 },
];

describe("alarmAckStep", () => {
  it("sends as before without a login port (the provisional Engine)", () => {
    expect(alarmAckStep(undefined, null)).toBe("send");
  });

  it("asks for a login first and sends only with a session that may ACK", () => {
    const port = alarmSessionPort(vi.fn(), vi.fn());
    expect(alarmAckStep(port, null)).toBe("login");
    expect(alarmAckStep(port, SESSION)).toBe("send");
    expect(alarmAckStep(port, { ...SESSION, canAck: false })).toBe("denied");
  });
});

describe("the server feed's ACK", () => {
  it("sends the items shown once under the snapshot's connection", async () => {
    const invoke = vi.fn(async (command: string) => {
      if (command === "server_alarm_snapshot") return snapshotOf("c1");
      if (command === "server_alarm_ack")
        return {
          connectionId: "c1",
          results: [
            { id: "a1", occurrence: "o1", recurrence: 2, result: "accepted" },
            {
              id: "a2",
              occurrence: "o2",
              recurrence: 1,
              result: "other_occurrence",
            },
          ],
        };
      throw new Error(command);
    });
    const feed = serverAlarmFeed(invoke, vi.fn());
    const shown = await feed.snapshot();
    expect(shown.server?.connectionId).toBe("c1");
    const results = await feed.ack!(ITEMS, {
      connectionId: shown.server!.connectionId,
      sessionGeneration: SESSION.generation,
    });
    expect(invoke).toHaveBeenLastCalledWith("server_alarm_ack", {
      generation: 3,
      request: {
        connectionId: "c1",
        items: [
          { id: "a1", occurrence: "o1", recurrence: 2 },
          { id: "a2", occurrence: "o2", recurrence: 1 },
        ],
      },
    });
    expect(results.map((r) => alarmAckResultText(r.result))).toEqual([
      "",
      "別の回になっていました。もう一度確かめてください",
    ]);
  });

  it("never sends again after a refusal or an unknown result", async () => {
    for (const code of [
      "alarm_session_expired",
      "alarm_session_changed",
      "alarm_uncertain",
      "unreachable",
    ]) {
      const invoke = vi.fn(async (command: string) => {
        if (command === "server_alarm_snapshot") return snapshotOf("c1");
        throw { code, message: "x" };
      });
      const feed = serverAlarmFeed(invoke, vi.fn());
      await feed.snapshot();
      await expect(
        feed.ack!(ITEMS, { connectionId: "c1", sessionGeneration: 3 }),
      ).rejects.toMatchObject({ code });
      expect(
        invoke.mock.calls.filter(([c]) => c === "server_alarm_ack"),
      ).toHaveLength(1);
    }
  });

  it("sends nothing before a snapshot names the connection", async () => {
    const invoke = vi.fn();
    const feed = serverAlarmFeed(invoke, vi.fn());
    await expect(feed.ack!(ITEMS)).rejects.toMatchObject({
      code: "alarm_connection_changed",
    });
    await expect(
      feed.ack!(ITEMS, { connectionId: null, sessionGeneration: 3 }),
    ).rejects.toMatchObject({ code: "alarm_connection_changed" });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("sends under the shown snapshot's connection, never a later fetch's", async () => {
    // 表示中の行は c1 の snapshot から。取り直した c2 の snapshot は画面に採られていない。
    let connection = "c1";
    const invoke = vi.fn(async (command: string) => {
      if (command === "server_alarm_snapshot") return snapshotOf(connection);
      if (command === "server_alarm_ack")
        throw { code: "alarm_connection_changed", message: "x" };
      throw new Error(command);
    });
    const feed = serverAlarmFeed(invoke, vi.fn());
    const shown = await feed.snapshot();
    connection = "c2";
    expect((await feed.snapshot()).server?.connectionId).toBe("c2");
    await expect(
      feed.ack!(ITEMS, {
        connectionId: shown.server!.connectionId,
        sessionGeneration: 3,
      }),
    ).rejects.toMatchObject({ code: "alarm_connection_changed" });
    const sent = invoke.mock.calls.filter(([c]) => c === "server_alarm_ack");
    expect(sent).toHaveLength(1);
    expect(
      (sent[0] as unknown[])[1] as { request: { connectionId: string } },
    ).toMatchObject({ request: { connectionId: "c1" } });
  });

  it("sends nothing without the login the screen showed", async () => {
    const invoke = vi.fn();
    const feed = serverAlarmFeed(invoke, vi.fn());
    await expect(
      feed.ack!(ITEMS, { connectionId: "c1", sessionGeneration: null }),
    ).rejects.toMatchObject({ code: "alarm_session_changed" });
    expect(invoke).not.toHaveBeenCalled();
  });
});

describe("the login port", () => {
  it("logs in needing alarm.ack and sends no ACK", async () => {
    const invoke = vi.fn(async () => SESSION);
    const port = alarmSessionPort(invoke, vi.fn());
    await expect(port.login("op", "pw", "c1")).resolves.toEqual(SESSION);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("server_alarm_login", {
      connectionId: "c1",
      username: "op",
      password: "pw",
      need: "ack",
    });
  });

  it("counts this window while it shows the session and releases it once", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "server_alarm_session_watch" ? 7 : null,
    );
    const port = alarmSessionPort(invoke, vi.fn());
    const release = await port.watch();
    expect(invoke).toHaveBeenCalledWith("server_alarm_session_watch");
    release();
    release();
    expect(
      invoke.mock.calls.filter(([c]) => c === "server_alarm_session_unwatch"),
    ).toEqual([["server_alarm_session_unwatch", { handle: 7 }]]);
  });

  it("follows the host's session event (null when dropped)", async () => {
    let handler: ((event: { payload: unknown }) => void) | undefined;
    const listen = vi.fn(async (_event: string, h: typeof handler) => {
      handler = h;
      return () => {};
    }) as never;
    const port = alarmSessionPort(vi.fn(), listen);
    const seen: (AlarmServerSession | null)[] = [];
    await port.subscribe((s) => seen.push(s));
    handler!({ payload: SESSION });
    handler!({ payload: null });
    expect(seen).toEqual([SESSION, null]);
  });
});

describe("texts", () => {
  it("tells each ACK result of §6.2", () => {
    const text = (result: string) =>
      alarmAckResultText(
        serverAckResultOf({ id: "a", occurrence: "o", recurrence: 1, result })
          .result,
      );
    expect(text("accepted")).toBe("");
    expect(text("already_acknowledged")).toBe("既に確認済みです");
    expect(text("not_found")).toBe(
      "警報が見つかりません（定義が変わりました）",
    );
    expect(text("store_error")).toBe(
      "警報サーバーが履歴に書けないため確認できませんでした",
    );
    expect(text("engine_stopped")).toBe("定義が未適用か、判定が止まっています");
    expect(text("hub_mismatch")).toBe(
      "警報サーバーが別の Hub を検出しています",
    );
    expect(text("internal_error")).toBe("警報サーバーの内部の誤り");
    expect(text("from_the_future")).toBe("結果不明（from_the_future）");
    expect(text("toString")).toBe("結果不明（toString）");
  });

  it("tells the refusals and the login errors", () => {
    expect(alarmServerAckRefusalText("alarm_session_expired")).toMatch(
      /^ログインが切れました/,
    );
    expect(alarmServerAckRefusalText("alarm_permission_denied")).toBe(
      "この利用者には権限がありません。",
    );
    expect(alarmServerAckRefusalText("alarm_uncertain")).toMatch(/^結果不明/);
    expect(alarmServerAckRefusalText("alarm_session_changed")).toMatch(
      /^ログインしている人が変わりました/,
    );
    expect(alarmLoginErrorText("alarm_session_changed")).toMatch(
      /ログインし直してください/,
    );
    expect(alarmLoginErrorText("alarm_login_locked")).toMatch(/しばらく待って/);
    expect(alarmLoginErrorText("alarm_permission_denied")).toBe(
      "この利用者には ACK の権限がありません。",
    );
    expect(alarmSessionText(SESSION)).toBe("警報サーバー: ログイン中 op");
    expect(alarmErrorCode({ code: "x", message: "y" })).toBe("x");
    expect(alarmErrorCode("plain")).toBe("plain");
  });
});
