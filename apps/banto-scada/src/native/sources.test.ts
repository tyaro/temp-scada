import { beforeEach, expect, it, vi } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import { parseProject } from "../lib/project";
import {
  editorReadStart,
  hubReadLost,
  nativeReadSource,
  nativeSources,
  runtimeReadStart,
} from "./sources";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

beforeEach(() => {
  tauri.invoke.mockReset().mockResolvedValue(undefined);
  tauri.listen.mockReset().mockResolvedValue(vi.fn());
});

it("delivers only the active native subscription and retires it on close", async () => {
  const project = parseProject(JSON.stringify(sample));
  const receive = vi.fn().mockReturnValue(true);
  const close = vi.fn();
  const begin = vi.fn(() => ({ receive, close, fail: vi.fn() }));
  const source = nativeSources().readSource;
  const retire = source.subscribe(project, begin);
  await vi.waitFor(() =>
    expect(tauri.invoke).toHaveBeenCalledWith("hub_read_start", {
      projectJson: JSON.stringify(project),
      subscriptionId: expect.any(String),
    }),
  );
  const subscriptionId = tauri.invoke.mock.calls[0][1].subscriptionId;
  const listener = tauri.listen.mock.calls[0][1];
  listener({ payload: { subscriptionId: "retired", update: { sequence: 1 } } });
  expect(receive).not.toHaveBeenCalled();
  listener({ payload: { subscriptionId, update: { sequence: 2 } } });
  expect(receive).toHaveBeenCalledOnce();
  retire();
  expect(close).toHaveBeenCalledOnce();
  await vi.waitFor(() =>
    expect(tauri.invoke).toHaveBeenCalledWith("hub_read_stop", {
      subscriptionId,
    }),
  );
  listener({ payload: { subscriptionId, update: { sequence: 3 } } });
  expect(receive).toHaveBeenCalledOnce();
});

it("fails a delivery when the native read command rejects", async () => {
  tauri.invoke.mockRejectedValueOnce(Error("unavailable"));
  const project = parseProject(JSON.stringify(sample));
  const fail = vi.fn();
  nativeSources().readSource.subscribe(project, () => ({
    receive: vi.fn(),
    close: vi.fn(),
    fail,
  }));
  await vi.waitFor(() => expect(fail).toHaveBeenCalledOnce());
});

it("retires an in-flight start before starting the replacement", async () => {
  let finishFirst!: () => void;
  const firstStart = new Promise<void>((resolve) => {
    finishFirst = resolve;
  });
  let starts = 0;
  tauri.invoke.mockImplementation((name) => {
    if (name === "hub_read_start" && ++starts === 1) return firstStart;
    return Promise.resolve();
  });
  const project = parseProject(JSON.stringify(sample));
  const source = nativeSources().readSource;
  const begin = () => ({ receive: vi.fn(), close: vi.fn(), fail: vi.fn() });
  const retire = source.subscribe(project, begin);
  await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledTimes(1));
  retire();
  source.subscribe(project, begin);
  await vi.waitFor(() => expect(tauri.listen).toHaveBeenCalledTimes(2));
  expect(tauri.invoke).toHaveBeenCalledTimes(1);
  finishFirst();
  await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledTimes(3));
  expect(tauri.invoke.mock.calls.map(([name]) => name)).toEqual([
    "hub_read_start",
    "hub_read_stop",
    "hub_read_start",
  ]);
});

it("starts a Runtime read without sending the Project", async () => {
  const project = parseProject(JSON.stringify(sample));
  nativeReadSource(runtimeReadStart).subscribe(project, () => ({
    receive: vi.fn(),
    close: vi.fn(),
    fail: vi.fn(),
  }));
  await vi.waitFor(() =>
    expect(tauri.invoke).toHaveBeenCalledWith("runtime_read_start", {
      subscriptionId: expect.any(String),
    }),
  );
  expect(tauri.invoke).not.toHaveBeenCalledWith(
    "hub_read_start",
    expect.anything(),
  );
});

it.each([
  ["Editor", editorReadStart],
  ["Runtime", runtimeReadStart],
])(
  "%s says that a malformed frame is refused, and goes on",
  async (_, start) => {
    const project = parseProject(JSON.stringify(sample));
    const receive = vi.fn().mockReturnValueOnce(false).mockReturnValue(true);
    const onStream = vi.fn();
    const retire = nativeReadSource(start, onStream).subscribe(project, () => ({
      receive,
      close: vi.fn(),
      fail: vi.fn(),
    }));
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalled());
    const { subscriptionId } = tauri.invoke.mock.calls[0][1];
    const listener = tauri.listen.mock.calls[0][1];
    const send = (update: unknown) =>
      listener({ payload: { subscriptionId, update } });

    send({ text: { connection: "live", readings: {} }, slots: { slots: {} } });
    expect(onStream).toHaveBeenLastCalledWith(
      "表示データを検証できません",
      undefined,
    );
    send({ text: { connection: "live", readings: {} }, slots: { slots: [] } });
    expect(onStream).toHaveBeenLastCalledWith(
      "受信中",
      expect.objectContaining({ connection: "live", noTags: true }),
    );
    retire();
  },
);

it("holds a lost Hub through the retries until values can be read", () => {
  // The first connection, and a frame that was not accepted, are not a loss.
  expect(hubReadLost(false, { connection: "connecting" })).toBe(false);
  expect(hubReadLost(false, undefined)).toBe(false);
  const lost = { connection: "reconnecting", lastError: "hub_unreachable" };
  expect(hubReadLost(false, lost)).toBe(true);
  expect(hubReadLost(true, { connection: "handshaking" })).toBe(true);
  expect(hubReadLost(true, undefined)).toBe(true);
  expect(hubReadLost(true, { connection: "live" })).toBe(false);
  expect(hubReadLost(true, { connection: "unbound" })).toBe(false);
  // Without tags nothing is read: no error left means that the loss is over.
  const noTags = { lastError: null, noTags: true };
  for (const connection of ["connecting", "stopped"]) {
    expect(hubReadLost(true, { ...noTags, connection })).toBe(false);
    expect(hubReadLost(true, { ...noTags, connection, noTags: false })).toBe(
      true,
    );
    expect(hubReadLost(true, { ...noTags, connection, lastError: "x" })).toBe(
      true,
    );
  }
  expect(hubReadLost(true, { ...noTags, connection: "handshaking" })).toBe(
    true,
  );
  expect(hubReadLost(false, { ...lost, noTags: true })).toBe(true);
  // A read the server refused is not being connected again.
  expect(hubReadLost(false, { connection: "stopped", lastError: "x" })).toBe(
    false,
  );
});
