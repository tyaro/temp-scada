import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import {
  duplicateAutomation,
  missingDoneId,
  newAutomation,
  type Automation,
} from "./automations";
import {
  automationFormCommand,
  automationFormValues,
} from "./designer/forms/automation-form";
import { applyCommand } from "./editor";
import { parseProject, type Project } from "./project";

const ID_A = "0199f6a1-0000-7000-8000-0000000000a1";
const ID_B = "0199f6a1-0000-7000-8000-0000000000b2";
const ID_C = "0199f6a1-0000-7000-8000-0000000000c3";
const form = (values: Record<string, string>) => ({
  get: (key: string) => values[key] ?? null,
});
const handshake: Automation = {
  id: ID_A,
  name: "受付",
  enabled: true,
  trigger: { kind: "risingEdge", tag: "PLC.REQ" },
  handshake: {
    done: "PLC.DONE",
    ng: "PLC.NG",
    errorCode: "PLC.ERR",
    requestOffTimeoutMs: 5000,
  },
  action: { kind: "write", target: "PLC.OUT", value: { tag: "PLC.IN" } },
  limit: { perMinute: 120 },
};
const plain = (over: Partial<Automation>): Automation => ({
  id: ID_A,
  name: "処理",
  enabled: false,
  trigger: { kind: "timer", periodMs: 1000 },
  action: { kind: "write", target: "PLC.OUT", value: { constant: 1.5 } },
  ...over,
});

describe("automation commands", () => {
  const edit = (
    project: Project,
    command: Parameters<typeof applyCommand>[1],
  ) => applyCommand(project, command, "edit");
  const base = () => parseProject(JSON.stringify(sample));

  it("adds, changes, duplicates and removes, and drops an empty list", () => {
    let project = base();
    const added = newAutomation([], ID_A);
    // Its tags are placeholders, so it does not run as made.
    expect(added.enabled).toBe(false);
    project = edit(project, { type: "add-automation", automation: added });
    expect(newAutomation(project.automations!, ID_B).name).toBe("新しい処理 2");
    project = edit(project, {
      type: "update-automation",
      automation: handshake,
    });
    project = edit(project, {
      type: "duplicate-automation",
      automationId: ID_A,
      id: ID_B,
    });
    // The handshake's tags cannot be shared; the copy does not run yet.
    const { handshake: _, ...copied } = handshake;
    expect(project.automations).toEqual([
      handshake,
      {
        ...copied,
        id: ID_B,
        name: "受付 コピー",
        enabled: false,
        trigger: { kind: "risingEdge", tag: "TAG.TRIGGER" },
      },
    ]);
    const timer = plain({ id: ID_C, enabled: true });
    project = edit(project, { type: "add-automation", automation: timer });
    for (const automationId of [ID_A, ID_B, ID_C])
      project = edit(project, { type: "remove-automation", automationId });
    expect("automations" in project).toBe(false);
  });

  it("refuses what the server would refuse", () => {
    const project = edit(base(), {
      type: "add-automation",
      automation: handshake,
    });
    const other = plain({
      id: ID_B,
      action: {
        kind: "write",
        target: "PLC.DONE",
        value: { constant: true },
      },
    });
    expect(() =>
      edit(project, { type: "add-automation", automation: other }),
    ).toThrow("書込先にハンドシェイクの");
    expect(() =>
      edit(project, { type: "remove-automation", automationId: ID_B }),
    ).toThrow("見つかりません");
  });
});

describe("automation form", () => {
  const screenId = sample.screens[0].id;
  const rows: Automation[] = [
    handshake,
    plain({}),
    plain({ trigger: { kind: "timer", at: "06:30" } }),
    plain({ trigger: { kind: "valueChanged", tag: " PLC.V " } }),
    plain({
      trigger: { kind: "fallingEdge", tag: "PLC.V" },
      action: { kind: "write", target: "T", value: { constant: false } },
    }),
    plain({
      trigger: { kind: "risingEdge", tag: "PLC.V" },
      action: { kind: "write", target: "T", value: { constant: true } },
    }),
    plain({
      action: {
        kind: "showScreen",
        screenId,
        terminals: ["A"],
        expiresMs: 2000,
      },
    }),
  ];
  const batch: Automation = {
    ...handshake,
    action: {
      kind: "batchRecord",
      command: "batch_log",
      batchId: "PLC.BATCH",
      values: [{ column: "speed", tag: "PLC.IN" }],
    },
  };
  const told: Automation = {
    ...batch,
    handshake: { ...batch.handshake!, doneId: "PLC.DONE_ID" },
  };
  rows.unshift(batch, told);
  it("warns of a batch record without the number that is done with", () => {
    const tagsOf = (type: string) => [{ externalName: "PLC.BATCH", type }];
    expect(missingDoneId(told, tagsOf("i32"))).toBeUndefined();
    expect(missingDoneId(plain({}), null)).toBeUndefined();
    for (const tags of [null, [], tagsOf("u16")])
      expect(missingDoneId(batch, tags)).toMatch(
        /済みと読み違えることがあります。$/,
      );
    for (const type of ["i64", "string"])
      expect(missingDoneId(batch, tagsOf(type))).toContain(
        "16 bit か 32 bit の整数のタグにします",
      );
  });
  it("holds 256 values in a batch record", () => {
    const parse = (length: number) => {
      const values = Array.from({ length }, (_, n) => ({
        column: `v${n}`,
        tag: `PLC.V${n}`,
      }));
      const automation = { ...batch, action: { ...batch.action, values } };
      return parseProject(
        JSON.stringify({ ...sample, automations: [automation] }),
      );
    };
    expect(() => parse(256)).not.toThrow();
    expect(() => parse(257)).toThrow();
  });
  it("copies a batch record twice into a Project that is still valid", () => {
    const parsed = (automations: Automation[]) =>
      parseProject(JSON.stringify({ ...sample, automations })).automations!;
    const id = (n: number) => `0199f900-0000-7000-8000-0000000000${n}`;
    const one = duplicateAutomation([batch], batch, id(71));
    const two = duplicateAutomation([batch, one], batch, id(72));
    expect(parsed([batch, one, two])).toHaveLength(3);
    // 仮の名前は、別の処理の書込先とも重ねない。
    const writers = ["TAG.REQUEST", "TAG.DONE"].map((target, n) =>
      plain({
        id: id(73 + n),
        name: target,
        action: { kind: "write", target, value: { constant: true } },
      }),
    );
    const beside = duplicateAutomation([batch, ...writers], batch, id(75));
    expect(parsed([batch, ...writers, beside])).toHaveLength(4);
    expect(one).toMatchObject({ enabled: false, action: batch.action });
    expect(one.handshake).toEqual({
      done: "TAG.DONE",
      requestOffTimeoutMs: batch.handshake!.requestOffTimeoutMs,
    });
  });
  it("round-trips the committed values", () => {
    for (const automation of rows)
      expect(
        automationFormCommand(
          form(automationFormValues(automation)),
          automation,
        ),
      ).toEqual({ type: "update-automation", automation });
  });

  const change = (
    over: Record<string, string>,
    automation = handshake,
    tags?: { externalName: string; type: string }[],
  ) =>
    automationFormCommand(
      form({ ...automationFormValues(automation), ...over }),
      automation,
      tags,
    );
  it("makes a batch record of a write, and a write of a batch record", () => {
    const fields = {
      action: "batchRecord",
      command: "batch_log",
      batchId: "PLC.BATCH",
      batchValues: "speed\tPLC.IN",
    };
    const made = change(fields);
    expect(made).toEqual({
      type: "update-automation",
      automation: { ...batch, action: batch.action },
    });
    const back = change({ action: "write", target: "PLC.OUT" }, batch);
    expect(back).toMatchObject({
      automation: { action: { kind: "write", target: "PLC.OUT" } },
    });

    // Only a batch record tells a number.
    expect(change({ action: "write", target: "PLC.OUT" }, told)).toEqual(back);

    // The signal it needs is said before anything of the hidden fields.
    for (const [key, value] of [
      ["handshake", "no"],
      ["trigger", "period"],
    ])
      expect(() =>
        change({ ...fields, periodMs: "1000", [key]: value }),
      ).toThrow("完了を PLC に「返す」");
    for (const [key, value, message] of [
      ["command", "", "DB Command の名前を入力"],
      ["command", "Batch-Log", "DB Command の名前は、英小文字"],
      ["batchId", " ", "バッチの識別のタグを入力"],
      ["batchValues", "speed", "記録する値の 1 行目"],
    ])
      expect(() => change({ ...fields, [key]: value })).toThrow(message);
    expect(() =>
      change(fields, handshake, [
        ...["PLC.REQ", "PLC.DONE", "PLC.NG", "PLC.BATCH"].map((name) => ({
          externalName: name,
          type: "bit",
        })),
        { externalName: "PLC.ERR", type: "i16" },
        { externalName: "PLC.IN", type: "f32" },
      ]),
    ).toThrow("バッチの識別には");
  });

  it("opens no batch record whose tag names would break the lines of the field", () => {
    const open = (tag: string) => {
      const values = [{ column: "speed", tag }];
      const automation = { ...batch, action: { ...batch.action, values } };
      parseProject(JSON.stringify({ ...sample, automations: [automation] }));
    };
    expect(() => open(" PLC IN ")).not.toThrow();
    for (const tag of ["A\tB", "A\t", "\tA", "A\nb B", "A\r\nb B", "A\r"])
      expect(() => open(tag), JSON.stringify(tag)).toThrow();
  });

  it("drops the fields that are not shown", () => {
    const { handshake: _, ...rest } = handshake;
    expect(change({ trigger: "period", periodMs: "1000" })).toEqual({
      type: "update-automation",
      automation: { ...rest, trigger: { kind: "timer", periodMs: 1000 } },
    });
    expect(change({ handshake: "no" })).toEqual({
      type: "update-automation",
      automation: rest,
    });
    expect(
      change({ action: "write", target: "T", valueKind: "on" }, rows.at(-1)),
    ).toMatchObject({
      automation: {
        action: { kind: "write", target: "T", value: { constant: true } },
      },
    });
  });

  it("names the field that is missing or out of range", () => {
    for (const [over, message] of [
      [{ name: " " }, "処理の名前"],
      [{ triggerTag: " " }, "合図のタグ"],
      [{ trigger: "period" }, "周期"],
      [{ trigger: "period", periodMs: "50" }, "100〜86400000"],
      [{ trigger: "daily" }, "時刻"],
      [{ done: "" }, "完了（done）"],
      [{ requestOffTimeoutMs: "1.5" }, "整数"],
      [{ target: "" }, "書込先"],
      [{ valueKind: "number" }, "書く値"],
      [{ sourceTag: "" }, "元のタグ"],
      [{ perMinute: "0" }, "1 分の上限"],
    ] as [Record<string, string>, string][])
      expect(() => change(over)).toThrow(message);
  });

  it("checks the types only when the catalog has every tag", () => {
    const tags = ["REQ", "DONE", "NG", "ERR", "OUT", "IN"].map((name) => ({
      externalName: `PLC.${name}`,
      type: name === "ERR" ? "i16" : "bit",
    }));
    expect(() => change({}, handshake, tags)).not.toThrow();
    const wrong = tags.map((tag) => ({ ...tag, type: "i16" }));
    expect(() => change({}, handshake, wrong)).toThrow("bit 型");
    expect(() => change({}, handshake, wrong.slice(1))).not.toThrow();
  });
});
