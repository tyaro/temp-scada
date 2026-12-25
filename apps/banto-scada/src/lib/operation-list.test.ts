import { afterEach, describe, expect, it, vi } from "vitest";
import sample from "../../../../examples/process.project.json";
import type { EventIdentity } from "./event-reader";
import type { OperationHistoryRow } from "./operation-history";
import { notifyingOperationHost } from "./operation-faceplate";
import {
  newOperationEvents,
  OPERATION_LIST_PAGE,
  readOperationList,
  TAG_READ_TIMEOUT_MS,
} from "./operation-list";
import type { Project } from "./project";
import { TAG_HISTORY_LIMIT, type TagEvent } from "./tag-history";

const project = sample as unknown as Project;
const { projectId } = project.manifest;

const operation = (seq: number, atMs = seq * 1000) =>
  ({
    seq,
    id: `row-${seq}`,
    state: "finished",
    outcome: "ok",
    reason: null,
    requestedAtMs: atMs,
    finishedAtMs: atMs + 250,
    tag: "T",
    value: true,
    auditId: seq,
    user: "op",
    equipmentId: "e",
    equipmentCode: "P-101",
    slot: "running",
    input: null,
    repeatCount: 1,
  }) as unknown as OperationHistoryRow;
const tag = (seq: number, atMs = seq * 1000, id = projectId): TagEvent => ({
  seq,
  kind: "placed",
  user: "op",
  phase: "commissioning",
  terminal: { id: "t", name: "T" },
  atMs,
  projectId: id,
  equipmentId: "e",
});
const read = (
  rows: OperationHistoryRow[],
  tags: () => Promise<TagEvent[]>,
  answer: { projectId?: string | null; nextBeforeSeq?: number | null } = {},
) => {
  const history = vi.fn(async () => ({
    projectId,
    rows,
    nextBeforeSeq: null,
    ...answer,
  }));
  return {
    history,
    result: readOperationList({
      history: { history },
      tags: { history: tags },
      project,
    }),
  };
};
const keys = (entries: readonly { key: string }[]) =>
  entries.map(({ key }) => key);

afterEach(() => vi.useRealTimers());

describe("the rows of the operation list", () => {
  it("reads one page and mixes the tags of this Project by time", async () => {
    const { history, result } = read([operation(5), operation(3)], async () => [
      tag(9, 4000),
      tag(8, 4500, "other"),
    ]);
    expect(await result).toMatchObject({
      tagIssue: null,
      tagsTruncated: false,
    });
    expect(keys((await result).entries)).toEqual(["op-5", "tag-9", "op-3"]);
    expect(history).toHaveBeenCalledWith({ limit: OPERATION_LIST_PAGE });
  });

  it("keeps the newest page, and no tag older than the operations read", async () => {
    const rows = Array.from({ length: OPERATION_LIST_PAGE }, (_, i) =>
      operation(200 - i),
    );
    const { result } = read(
      rows,
      async () => [tag(2, 200_500), tag(1, 50_000)],
      {
        nextBeforeSeq: 101,
      },
    );
    const { entries } = await result;
    expect(entries).toHaveLength(OPERATION_LIST_PAGE);
    expect(entries[0].key).toBe("tag-2");
    expect(keys(entries)).not.toContain("tag-1");
  });

  it("shows the operations when the tags cannot be read or do not answer", async () => {
    const failed = await read([operation(1)], async () => {
      throw { code: "unreachable" };
    }).result;
    expect(keys(failed.entries)).toEqual(["op-1"]);
    expect(failed.tagIssue).toEqual({ error: { code: "unreachable" } });

    vi.useFakeTimers();
    const { result } = read([operation(1)], () => new Promise(() => {}));
    await vi.advanceTimersByTimeAsync(TAG_READ_TIMEOUT_MS);
    expect((await result).tagIssue).not.toBeNull();
    expect(keys((await result).entries)).toEqual(["op-1"]);
  });

  it("does not show the rows of another applied Project", async () => {
    for (const id of ["other", null])
      await expect(
        read([], async () => [], { projectId: id }).result,
      ).rejects.toBe("project_changed");
  });

  it("says so only when a tag it did not read may be missing", async () => {
    const tags = (newest: number) =>
      Array.from({ length: TAG_HISTORY_LIMIT }, (_, i) =>
        tag(newest - i, (newest - i) * 1000, "other"),
      );
    const rows = Array.from({ length: OPERATION_LIST_PAGE }, (_, i) =>
      operation(5000 - i),
    );
    const truncated = async (newest: number, page = rows) =>
      (await read(page, async () => tags(newest)).result).tagsTruncated;
    expect(await truncated(5000)).toBe(false);
    expect(await truncated(5950)).toBe(true);
    expect(await truncated(5000, rows.slice(0, 3))).toBe(true);
  });
});

describe("the new operations", () => {
  const row = (key: string, seq: number, atMs = seq): EventIdentity => ({
    seq,
    atMs,
    history: "",
    key,
  });
  const ops = (from: number, to: number) =>
    Array.from({ length: from - to + 1 }, (_, i) => row("operation", from - i));

  it("counts what came above, and does not compare the two numberings", () => {
    const shown = [row("operation", 5), row("tag", 40, 4)];
    expect(newOperationEvents(shown, shown, 3)).toEqual({
      kind: "count",
      count: 0,
    });
    expect(newOperationEvents(shown, [row("tag", 41, 6), ...shown], 3)).toEqual(
      { kind: "count", count: 1 },
    );
    expect(newOperationEvents(shown, ops(9, 7), 3)).toEqual({
      kind: "atLeast",
      count: 3,
    });
    expect(
      newOperationEvents(shown, [row("tag", 90, 10), ...ops(9, 8)], 3),
    ).toEqual({ kind: "unknown" });
  });

  it("does not state a count when a row came in below the top", () => {
    const shown = [row("operation", 9), row("operation", 5)];
    expect(
      newOperationEvents(shown, [shown[0], row("tag", 3, 7), shown[1]], 100),
    ).toEqual({ kind: "unknown" });
    // 一番下より古い行は、読める範囲が動いただけ。
    expect(
      newOperationEvents(shown, [...shown, row("tag", 2, 1)], 100),
    ).toEqual({ kind: "count", count: 0 });
  });
});

describe("the notice of a write", () => {
  it("follows every write and batch row, also a failed one", async () => {
    const written = vi.fn();
    const host = notifyingOperationHost(
      {
        simulated: false,
        projectId: "p",
        projectDigest: "d",
        view: vi.fn(),
        write: vi
          .fn()
          .mockResolvedValueOnce("ok")
          .mockRejectedValueOnce("lost"),
        batch: {
          simulated: false,
          cancel: vi.fn(),
          run: vi.fn(async (_, onProgress) => {
            onProgress("row");
            return "done";
          }),
        },
      } as any,
      written,
    );
    await expect(host.write({} as any)).resolves.toBe("ok");
    await expect(host.write({} as any)).rejects.toBe("lost");
    expect(written).toHaveBeenCalledTimes(2);
    const progress = vi.fn();
    await expect(host.batch!.run({} as any, progress)).resolves.toBe("done");
    expect(progress).toHaveBeenCalledWith("row");
    expect(written).toHaveBeenCalledTimes(4);
  });
});
