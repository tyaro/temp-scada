import { describe, expect, it } from "vitest";
import sample from "../../../../examples/screen-template.project.json";
import { usageLabel } from "./binding-references";
import { catalogIndex } from "./equipment-binding-table";
import { parseProject, type Project, type Shape } from "./project";
import { expandProject } from "./screen-template";
import { checkScreenTags, savedPlacement } from "./tag-check";

const load = (value: unknown) => parseProject(JSON.stringify(value));
const index = (tags: Record<string, string>, disabled: string[] = []) =>
  catalogIndex({
    revision: "test",
    groups: [],
    tags: Object.entries(tags).map(([externalName, type]) => ({
      id: externalName,
      groupId: "",
      name: externalName,
      externalName,
      type,
      description: "",
      enabled: !disabled.includes(externalName),
    })),
  });
const base = load(sample);
const [one, two, three] = base.screens[1].template!.instances.map(
  (row) => row.id,
);
const full = Object.fromEntries(
  [1, 2, 3].flatMap((n) => [
    [`LINE1.AN${n}.PV`, "f64"],
    [`LINE1.AN${n}.RUN`, "bit"],
  ]),
);

describe("画面のタグと Hub のタグ一覧との照合（#536 T3）", () => {
  it("ひな形は行の値を埋めた後の名前で照合し、ページと部品を示す", () => {
    expect(checkScreenTags(expandProject(base), index(full))).toEqual({
      names: 6,
      missing: [],
      incompatible: [],
    });
    const { ["LINE1.AN2.PV"]: _, ...rest } = full;
    const result = checkScreenTags(
      expandProject(base),
      index({ ...rest, "LINE1.AN3.PV": "bit" }),
    );
    expect(result.missing.map((item) => item.externalName)).toEqual([
      "LINE1.AN2.PV",
    ]);
    const [usage] = result.missing[0].usages;
    expect(usage).toMatchObject({
      screenId: two,
      screenName: "分析装置 2号機",
    });
    expect(result.incompatible).toMatchObject([
      { externalName: "LINE1.AN3.PV", usages: [{ screenId: three }] },
    ]);
    // ページの部品から、ひな形の部品と行に戻れる。
    const place = savedPlacement(base, usage.screenId, usage.objectId)!;
    expect(place).toMatchObject({ screenId: base.screens[1].id, rowId: two });
    const object = base.screens[1].objects.find(
      ({ id }) => id === place.objectId,
    )!;
    expect(object.shape).toMatchObject({
      binding: { externalName: "{prefix}.PV" },
    });
    expect(savedPlacement(base, one, "無い部品")).toBeNull();
    expect(savedPlacement(base, "無い画面", object.id)).toBeNull();
    expect(savedPlacement(base, base.screens[0].id, "x")).toEqual({
      screenId: base.screens[0].id,
      objectId: "x",
      rowId: null,
    });
  });
  it("使う型ごとに確かめ、無効なタグは型が合わない扱いにする", () => {
    const text = { true: { text: "運転" }, false: { text: "停止" } };
    const shapes = [
      { type: "text", binding: { externalName: "A" } },
      { type: "text", binding: { externalName: "A" }, boolDisplay: text },
      { type: "level", binding: { externalName: "A" } },
      { type: "polyline", binding: { externalName: "A" } },
      {
        type: "rectangle",
        binding: { externalName: "A" },
        label: { binding: { externalName: "A" }, stateDisplay: {} },
      },
      {
        type: "table",
        cells: [
          [{ binding: { externalName: "A" } }],
          [{ binding: { externalName: "B" }, boolDisplay: text }],
        ],
      },
    ] as unknown as Shape[];
    const project = {
      screens: [
        {
          id: "s",
          name: "画面",
          objects: shapes.map((shape, order) => ({
            id: `${order}`,
            order,
            shape,
          })),
        },
      ],
    } as unknown as Project;
    const labels = (type: string, disabled: string[] = []) => {
      const result = checkScreenTags(
        project,
        index({ A: type, B: "bit" }, disabled),
      );
      expect(result.missing).toEqual([]);
      return result.incompatible.flatMap(({ usages }) =>
        usages.map(usageLabel),
      );
    };
    expect(labels("f64")).toEqual(["Text 1", "線 3", "矩形 4 · 塗り"]);
    expect(labels("bit")).toEqual([
      "Text 0",
      "液位 2",
      "矩形 4 · 文字",
      "表 5",
    ]);
    expect(labels("f64", ["A"])).toHaveLength(7);
    expect(labels("string")).toHaveLength(7);
  });
});
