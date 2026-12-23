import { describe, expect, it } from "vitest";
import {
  frame,
  nativeProjectFiles,
  runtimeAlarmFeed,
  unframe,
  type RawInvoke,
} from "./project-file";
import { ProjectFileError } from "../lib/project-file-service";

const encoder = new TextEncoder();

describe("nativeProjectFiles", () => {
  it("passes switch confirmation separately from unacknowledged rounds", async () => {
    const calls: { command: string; args: unknown }[] = [];
    const invoke: RawInvoke = async (command, args) => {
      calls.push({ command, args });
      return { status: "applied" };
    };
    await nativeProjectFiles(invoke).apply?.(4, [], "project-a");
    expect(calls).toEqual([
      {
        command: "alarm_apply",
        args: { fileId: 4, confirmed: [], confirmedSwitchFrom: "project-a" },
      },
    ]);
  });

  it("gives Runtime the alarm feed without the Editor-only sound import", async () => {
    const commands: string[] = [];
    const invoke: RawInvoke = async (command) => {
      commands.push(command);
      return [];
    };
    const feed = runtimeAlarmFeed(invoke);
    expect(feed.importAlarmSound).toBeUndefined();
    expect(feed.resetAlarmSound).toBeDefined();
    await feed.ack!([]);
    expect(commands).toEqual(["alarm_ack"]);
  });

  it("names alarm_ack and alarm_history's arguments as the host reads them", async () => {
    const calls: { command: string; args: unknown }[] = [];
    const invoke: RawInvoke = async (command, args) => {
      calls.push({ command, args });
      return [];
    };
    const feed = nativeProjectFiles(invoke).alarmFeed!;
    await feed.ack!([
      { conditionId: "a:hh", occurrence: "o-1", recurrence: 2 },
    ]);
    await feed.history!({
      beforeSeq: 10,
      fromMs: 1,
      toMs: null,
      kind: "occurred",
      limit: 100,
    });
    await feed.silenceBuzzer!();
    expect(calls).toEqual([
      {
        command: "alarm_ack",
        args: {
          items: [{ conditionId: "a:hh", occurrence: "o-1", recurrence: 2 }],
        },
      },
      {
        command: "alarm_history",
        args: {
          beforeSeq: 10,
          fromMs: 1,
          toMs: null,
          kind: "occurred",
          limit: 100,
        },
      },
      { command: "alarm_buzzer_silence", args: undefined },
    ]);
  });

  it("names the terminal settings commands as the host reads them", async () => {
    const calls: { command: string; args: unknown }[] = [];
    const invoke: RawInvoke = async (command, args) => {
      calls.push({ command, args });
      return command === "alarm_sound_import" ? null : {};
    };
    const feed = nativeProjectFiles(invoke).alarmFeed!;
    const settings = {
      retention: { kind: "count" as const, days: 30, count: 20_000 },
      reread: {
        intervalSec: 10,
        timeoutSec: 5,
        failureLimitSec: 30,
        reconnectFailures: 3,
      },
    };
    await feed.alarmSettings!();
    await feed.setAlarmSettings!(settings);
    expect(await feed.importAlarmSound!("en")).toBeNull();
    await feed.resetAlarmSound!();
    await feed.testAlarmSound!();
    expect(calls).toEqual([
      { command: "alarm_settings_get", args: undefined },
      { command: "alarm_settings_set", args: { settings } },
      { command: "alarm_sound_import", args: { locale: "en" } },
      { command: "alarm_sound_reset", args: undefined },
      { command: "alarm_sound_test", args: undefined },
    ]);
  });

  it("turns a terminal settings refusal into the host's reason", async () => {
    const invoke: RawInvoke = async () => {
      throw "invalidSound:notWav";
    };
    await expect(
      nativeProjectFiles(invoke).alarmFeed!.importAlarmSound!("ja"),
    ).rejects.toMatchObject({ reason: "invalidSound:notWav" });
  });

  it("turns an ACK refusal into the host's reason", async () => {
    const invoke: RawInvoke = async () => {
      throw "forbidden";
    };
    await expect(
      nativeProjectFiles(invoke).alarmFeed!.ack!([]),
    ).rejects.toMatchObject({ reason: "forbidden" });
  });

  it("frames the save request as the host reads it", async () => {
    const calls: { command: string; args: unknown }[] = [];
    const invoke: RawInvoke = async (command, args) => {
      calls.push({ command, args });
      return {
        status: "saved",
        fileId: 4,
        fileName: "plant.json",
        apply: null,
      };
    };
    const saved = await nativeProjectFiles(invoke).save({
      fileId: 3,
      format: "json",
      name: "工程",
      saveAs: false,
      content: encoder.encode("{}"),
    });
    expect(saved).toEqual({ fileId: 4, fileName: "plant.json", apply: null });
    expect(calls[0].command).toBe("project_save");
    const { header, body } = unframe(calls[0].args as Uint8Array);
    expect(header).toEqual({
      fileId: 3,
      format: "json",
      name: "工程",
      saveAs: false,
    });
    expect(new TextDecoder().decode(body)).toBe("{}");
  });

  it("reads the opened file from the host's frame", async () => {
    const invoke: RawInvoke = async () =>
      frame(
        { status: "opened", fileId: 7, fileName: "第1工程.json" },
        encoder.encode('{"a":1}'),
      ).buffer as ArrayBuffer;
    const opened = await nativeProjectFiles(invoke).open();
    expect(opened?.fileId).toBe(7);
    expect(opened?.file.name).toBe("第1工程.json");
    expect(await opened?.file.text()).toBe('{"a":1}');
  });

  it("answers null for a cancelled dialog", async () => {
    const service = nativeProjectFiles(async (command) =>
      command === "project_open"
        ? frame({ status: "cancelled" }, new Uint8Array()).buffer
        : { status: "cancelled" },
    );
    expect(await service.open()).toBeNull();
    expect(
      await service.save({
        fileId: null,
        format: "package",
        name: "A",
        saveAs: true,
        content: encoder.encode("PK"),
      }),
    ).toBeNull();
  });

  it("turns the host's refusal into a readable error", async () => {
    const service = nativeProjectFiles(async () => {
      throw "unauthorized";
    });
    const error = await service
      .save({
        fileId: null,
        format: "json",
        name: "A",
        saveAs: false,
        content: encoder.encode("{}"),
      })
      .catch((e) => e);
    expect(error).toBeInstanceOf(ProjectFileError);
    expect(error.reason).toBe("unauthorized");
    expect(error.message).toBe(
      "Project の保存には Admin でのログインが必要です。",
    );
  });

  it("refuses a cut frame", () => {
    expect(() => unframe(new Uint8Array([9, 0, 0, 0, 123]))).toThrow(
      ProjectFileError,
    );
  });
});
