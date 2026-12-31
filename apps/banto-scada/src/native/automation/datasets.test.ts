import { describe, expect, it, vi } from "vitest";
import { DatasetExporter } from "./dataset-export.svelte";
import {
  buildQuery,
  cellText,
  createDatasetHost,
  datasetIssue,
  emptyInput,
  filterChoices,
  isOtherHub,
  newFilter,
  sortText,
  valueText,
  type DatasetList,
} from "./datasets";

const field = (name: string, type: string, nullable = false) => ({
  name,
  type,
  nullable,
});
const list: DatasetList = {
  hubId: "hub-1",
  key: "k-1",
  name: "batches",
  contractVersion: "v-1",
  args: [field("line", "string"), field("lot", "int32", true)],
  columns: [
    field("at", "timestamp"),
    field("ok", "bool"),
    field("shape", "geometry"),
  ],
  page: {
    filters: [
      { column: "at", ops: ["gte", "near", "isNull"] },
      { column: "ok", ops: ["eq"] },
      { column: "shape", ops: ["eq"] },
      { column: "gone", ops: ["eq"] },
    ],
    sorts: [
      [
        { column: "at", direction: "desc" },
        { column: "ok", direction: "asc" },
      ],
    ],
  },
};

describe("the conditions of a list", () => {
  it("offers only what this version knows of the definition", () => {
    expect(
      filterChoices(list).map(({ field, ops }) => [field.name, ops]),
    ).toEqual([
      ["at", ["gte", "isNull"]],
      ["ok", ["eq"]],
    ]);
    expect(sortText(list.page.sorts[0])).toBe("at（降順）、ok（昇順）");
  });

  it("sends every argument, and says which value is missing", () => {
    const input = emptyInput(list);
    expect(buildQuery(list, input)).toEqual({ missing: "lot", type: "int32" });
    input.args.lot.isNull = true;
    const [at, ok] = filterChoices(list).map(newFilter);
    input.filters = [at, ok];
    expect(buildQuery(list, input)).toEqual({
      missing: "at",
      type: "timestamp",
    });
    at.op = "isNull";
    expect(buildQuery(list, input)).toEqual({
      query: {
        hubId: "hub-1",
        key: "k-1",
        name: "batches",
        contractVersion: "v-1",
        // An empty text is a value.
        args: [
          { name: "line", value: "" },
          { name: "lot", value: null },
        ],
        filters: [
          { column: "at", op: "isNull", value: null },
          { column: "ok", op: "eq", value: "true" },
        ],
        sort: 0,
      },
    });
  });

  it("keeps a text and the digits as they are, and a time as the same moment", () => {
    expect(valueText("string", " a ")).toBe(" a ");
    expect(valueText("int64", " 9223372036854775807 ")).toBe(
      "9223372036854775807",
    );
    expect(valueText("decimal", " ")).toBeUndefined();
    // As the table shows it, whatever the time zone.
    for (const shown of [
      "2026-12-31 09:05:00",
      "2026-12-31 09:05:00.25",
      "2026-12-31 09:05:00.123456",
    ]) {
      const sent = valueText("timestamp", shown)!;
      expect(sent).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/);
      expect(cellText("timestamp", sent)).toBe(shown);
    }
    expect(valueText("timestamp", "2026/1/2")).toBe(
      valueText("timestamp", "2026-01-02 00:00:00"),
    );
    for (const wrong of ["x", "2026-02-30", "2026-01-01 24:00", "09:05"])
      expect(valueText("timestamp", wrong)).toBeUndefined();
    expect(cellText("string", "2026-12-31T00:00:00Z")).toBe(
      "2026-12-31T00:00:00Z",
    );
  });
});

describe("why nothing is shown", () => {
  it("tells what to do with the list shown", () => {
    for (const [kind, then] of [
      ["noKey", "names"],
      ["otherHub", "names"],
      ["keyChanged", "names"],
      ["changed", "list"],
      ["expired", "again"],
      ["unreachable", undefined],
    ])
      expect(datasetIssue({ kind }).then).toBe(then);
    expect(datasetIssue({ kind: "tooLarge", pageSize: 50 })).toMatchObject({
      then: "again",
      pageSize: 50,
    });
    expect(
      datasetIssue({ kind: "tooLarge", pageSize: null }).then,
    ).toBeUndefined();
  });

  it("names the column, the Hub's code and who may save", () => {
    expect(datasetIssue({ kind: "condition", name: "lot" }).text).toContain(
      "「lot」",
    );
    expect(datasetIssue({ kind: "hub", code: "other" }).text).toContain(
      "other",
    );
    expect(datasetIssue({ kind: "hub", code: "busy" }).text).toContain(
      "混んで",
    );
    expect(datasetIssue("forbidden").text).toContain("管理者だけ");
    expect(datasetIssue({ code: "no_answer" }).text).toContain(
      "答えがありません",
    );
  });

  it("does not take the case of a Hub's id for another Hub", () => {
    expect(isOtherHub("ab", "AB")).toBe(false);
    expect(isOtherHub("ab", undefined)).toBe(false);
    expect(isOtherHub("ab", "ac")).toBe(true);
  });
});

describe("the CSV file", () => {
  const built = buildQuery(
    { ...list, args: [] },
    {
      args: {},
      filters: [],
      sort: 0,
    },
  ) as { query: Parameters<DatasetExporter["start"]>[0] };

  function exporter() {
    let settle!: { resolve(v: unknown): void; reject(e: unknown): void };
    let rows: number | null = 100;
    const invoke = vi.fn(async (command: string) => {
      if (command === "server_dataset_export")
        return new Promise((resolve, reject) => (settle = { resolve, reject }));
      return command.endsWith("rows") ? rows : null;
    });
    const host = createDatasetHost(invoke as never);
    return {
      made: new DatasetExporter(() => host),
      invoke,
      settle: () => settle,
      rows: (n: number | null) => (rows = n),
    };
  }

  it("is not said to be stopped before the answer", async () => {
    vi.useFakeTimers();
    try {
      const { made, invoke, settle, rows } = exporter();
      const first = made.start(built.query);
      await vi.advanceTimersByTimeAsync(600);
      expect([made.name, made.rows]).toEqual(["batches", 100]);
      // One at a time.
      await made.start(built.query);
      await made.cancel();
      await made.cancel();
      const sent = invoke.mock.calls.map(([command]) => command);
      expect(sent.filter((c) => c === "server_dataset_export")).toHaveLength(1);
      expect(sent.filter((c) => c.endsWith("cancel"))).toHaveLength(1);
      expect([made.cancelling, made.result]).toEqual([true, null]);
      // The count is not lost when the host has ended it already.
      rows(null);
      await vi.advanceTimersByTimeAsync(600);
      expect(made.rows).toBe(100);
      // Too late: the file was complete.
      settle().resolve({ rows: 250 });
      await first;
      expect(made.name).toBeNull();
      expect(made.result).toEqual({
        text: expect.stringContaining("250 件"),
        failed: false,
      });

      const second = made.start(built.query);
      expect([made.cancelling, made.result, made.rows]).toEqual([
        false,
        null,
        0,
      ]);
      await made.cancel();
      settle().reject({ kind: "cancelled" });
      await second;
      expect(made.result?.text).toContain("やめました");
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("says nothing when no file was picked, and why when it failed", async () => {
    const { made, settle } = exporter();
    const none = made.start(built.query);
    settle().resolve(null);
    await none;
    expect(made.result).toBeNull();
    const failed = made.start(built.query);
    settle().reject({ kind: "file", reason: "disk full" });
    await failed;
    expect(made.result).toMatchObject({ failed: true });
    expect(made.result?.text).toContain("disk full");
  });
});
