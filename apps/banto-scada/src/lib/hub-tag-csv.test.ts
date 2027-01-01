import { describe, expect, it } from "vitest";
import symbolSlots from "../../../../examples/symbol-slots.project.json";
import { parseProject, type Project } from "./project";
import { catalogIndex } from "./equipment-binding-table";
import type { TagCatalog } from "./designer/tag-catalog";
import {
  HUB_TAG_CSV_COLUMNS,
  hubTagCsv,
  hubTagCsvFileName,
  serializeHubCsv,
  splitHubName,
} from "./hub-tag-csv";

const HEADER =
  "connection,group,name,address,dataType,stringLength,stringEncoding,unit,decimals,rawLo,rawHi,engLo,engHi,enabled,writable,tagKind,expression,retain,comment";
const TYPE = "type-pump";
function project(
  equipment: [string, string, [string, string | null][]][],
): Project {
  const next = parseProject(JSON.stringify(symbolSlots));
  next.equipmentTypes = [
    {
      id: TYPE,
      name: "ポンプ",
      slots: [
        { name: "run", type: "bool", direction: "read" },
        { name: "mode", type: "state", direction: "read" },
        { name: "flow", type: "number", direction: "read" },
      ],
    },
  ];
  next.equipment = equipment.map(([code, name, bindings], i) => ({
    id: `eq-${i}`,
    typeId: TYPE,
    code,
    name,
    bindings: bindings.map(([slotName, externalName]) => ({
      slotName,
      externalName,
    })),
  }));
  return next;
}
function lines(csv: string) {
  return csv.slice(1).split("\r\n");
}
const catalog = (names: string[]): TagCatalog => ({
  revision: "r",
  groups: [],
  tags: names.map((externalName, i) => ({
    id: `t${i}`,
    groupId: "g",
    name: externalName,
    externalName,
    type: "bit",
    description: "",
  })),
});

describe("hub tag csv", () => {
  it("writes the exact Hub header after a BOM with CRLF line ends", () => {
    expect(HUB_TAG_CSV_COLUMNS.join(",")).toBe(HEADER);
    const result = hubTagCsv(project([]), null, "tag");
    expect(result.csv).toBe(`\uFEFF${HEADER}\r\n`);
    expect(result.csv.charCodeAt(0)).toBe(0xfeff);
    expect(result.rows).toBe(0);
  });
  it("quotes commas, quotes and line breaks like the Hub", () => {
    expect(serializeHubCsv([["a,b", 'say "hi"', "x\ny", "plain"]])).toBe(
      '\uFEFF"a,b","say ""hi""","x\ny",plain\r\n',
    );
  });
  it("rejects names without three non-blank parts", () => {
    expect(splitHubName("PLC1.Line A.温度")).toEqual({
      parts: ["PLC1", "Line A", "温度"],
    });
    for (const name of [
      "a.b",
      "a..c",
      "a. .c",
      " a.b.c",
      "a,b.c.d",
      "a.b.c\u0007",
      `a.b.${"c".repeat(101)}`,
      'a.b.=HYPERLINK("https://example.com")',
      "+a.b.c",
      "a.-b.c",
      "a.b.@c",
    ])
      expect(splitHubName(name)).toHaveProperty("reason");
  });
  it("splits at the first two dots so only the tag part may hold dots", () => {
    expect(splitHubName("S7.Line1.Pump.A.Run")).toEqual({
      parts: ["S7", "Line1", "Pump.A.Run"],
    });
  });
  it("writes typed candidate rows in equipment and slot order", () => {
    const result = hubTagCsv(
      project([
        [
          "P-1",
          "主ポンプ",
          [
            ["flow", "PLC1.Pump1.Flow"],
            ["run", "PLC1.Pump1.Run"],
            ["mode", "PLC1.Pump1.Mode"],
          ],
        ],
        ["P-2", "予備", [["run", null]]],
      ]),
      null,
      "tag",
    );
    expect(result.checked).toBe(false);
    expect(result.rows).toBe(3);
    expect(lines(result.csv)).toEqual([
      HEADER,
      "PLC1,Pump1,Run,,bit,,,,,,,,,true,false,plc,,false,P-1 主ポンプ / run",
      "PLC1,Pump1,Mode,,u16,,,,,,,,,true,false,plc,,false,P-1 主ポンプ / mode",
      "PLC1,Pump1,Flow,,,,,,,,,,,true,false,plc,,false,P-1 主ポンプ / flow",
      "",
    ]);
  });
  it("leaves out names the tag list has and lists unsplittable names", () => {
    const result = hubTagCsv(
      project([
        [
          "P-1",
          "主ポンプ",
          [
            ["run", "PLC1.Pump1.Run"],
            ["mode", "PLC1.Pump1.Mode"],
            ["flow", "Pump1Flow"],
          ],
        ],
      ]),
      catalogIndex(catalog(["PLC1.Pump1.Run"])),
      "tag",
    );
    expect(result).toMatchObject({ rows: 1, registered: 1, checked: true });
    expect(result.invalid).toEqual([
      {
        equipmentCode: "P-1",
        slotName: "flow",
        externalName: "Pump1Flow",
        reason: expect.stringContaining("2個以上が必要"),
      },
    ]);
    expect(lines(result.csv)[1]).toMatch(/^PLC1,Pump1,Mode,/);
  });
  it("writes a shared name once and counts the other uses", () => {
    const result = hubTagCsv(
      project([
        ["P-1", "主", [["run", "PLC1.Common.Alarm"]]],
        [
          "P-2",
          "予備",
          [
            ["run", "PLC1.Common.Alarm"],
            ["flow", "PLC1.Common.Alarm"],
          ],
        ],
      ]),
      null,
      "tag",
    );
    expect(result.rows).toBe(1);
    // Different slot types leave the data type to the user.
    expect(lines(result.csv)[1]).toBe(
      "PLC1,Common,Alarm,,,,,,,,,,,true,false,plc,,false,P-1 主 / run ほか2件",
    );
  });
  it("keeps a formula-like comment as text and counts rows without a data type", () => {
    const result = hubTagCsv(
      project([
        [
          "=P-1",
          "主",
          [
            ["run", "PLC1.Pump1.Run"],
            ["flow", "PLC1.Pump1.Flow"],
          ],
        ],
      ]),
      null,
      "tag",
    );
    expect(result.untyped).toBe(1);
    expect(lines(result.csv)[1]).toBe(
      "PLC1,Pump1,Run,,bit,,,,,,,,,true,false,plc,,false,'=P-1 主 / run",
    );
  });
  it("names the file after the project with unsafe characters replaced", () => {
    expect(hubTagCsvFileName("ライン1")).toBe("hub-tags-ライン1.csv");
    expect(hubTagCsvFileName('a/b:"c"')).toBe("hub-tags-a_b__c_.csv");
    expect(hubTagCsvFileName("  ")).toBe("hub-tags-project.csv");
  });
});

describe("writable column", () => {
  it("is true only for names an operated slot writes, also when shared", () => {
    const next = project([
      [
        "P-1",
        "ポンプ1",
        [
          ["run", "A.B.run1"],
          ["flow", "A.B.flow1"],
        ],
      ],
      ["P-2", "ポンプ2", [["run", "A.B.shared"]]],
      ["P-3", "ポンプ3", [["flow", "A.B.shared"]]],
    ]);
    next.equipmentTypes![0].slots[0].write = {
      label: "運転指令",
      buttons: [{ label: "運転", value: true }],
    };
    const lines = hubTagCsv(next, null, "tag")
      .csv.replace("﻿", "")
      .split("\r\n");
    const column = HUB_TAG_CSV_COLUMNS.indexOf("writable");
    const writable = new Map(
      lines
        .slice(1, -1)
        .map((line) => line.split(","))
        .map((cells) => [cells[2], cells[column]]),
    );
    expect(writable).toEqual(
      new Map([
        ["run1", "true"],
        ["flow1", "false"],
        ["shared", "true"],
      ]),
    );
  });
});

describe("permission by the group", () => {
  it("leaves out the writable column and counts each group's names", () => {
    const next = project([
      [
        "P-1",
        "ポンプ1",
        [
          ["run", "A.mixed.run"],
          ["flow", "A.mixed.flow"],
        ],
      ],
      ["P-2", "ポンプ2", [["run", "A.write.run"]]],
      ["P-3", "ポンプ3", [["flow", "A.read.flow"]]],
      // Already in the Hub: no row, but it shares its group's permission.
      ["P-4", "ポンプ4", [["run", "A.read.known"]]],
      ["P-5", "ポンプ5", [["run", "A.old.known"]]],
      ["P-6", "ポンプ6", [["run", "unsplit"]]],
    ]);
    next.equipmentTypes![0].slots[0].write = {
      label: "運転指令",
      buttons: [{ label: "運転", value: true }],
    };
    const index = catalogIndex(catalog(["A.read.known", "A.old.known"]));
    const result = hubTagCsv(next, index, "group");
    const [header, first] = lines(result.csv);
    expect(header).toBe(HEADER.replace("writable,", ""));
    expect(first).toBe(
      "A,mixed,run,,bit,,,,,,,,,true,plc,,false,P-1 ポンプ1 / run",
    );
    expect(result.rows).toBe(4);
    expect(result.groups).toEqual([
      { connection: "A", group: "mixed", write: 1, read: 1 },
      { connection: "A", group: "write", write: 1, read: 0 },
      { connection: "A", group: "read", write: 1, read: 1 },
    ]);
  });
});
