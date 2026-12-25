import { describe, expect, it } from "vitest";
import sample from "../../../../examples/screen-template.project.json";
import expanded from "../../../../examples/screen-template.expanded.json";
import cases from "../../../../examples/screen-template-cases.json";
import { parseProject, serializeProject, type Project } from "./project";
import {
  deriveTemplateId,
  expandProject,
  screenEquipmentIds,
  substituteTemplateText,
} from "./screen-template";
import { bindingReferences } from "./binding-references";
import {
  createReadPresentationSession,
  readPresentationContext,
} from "./read-presentation";

interface Edit {
  path: string;
  value?: unknown;
}
/** 契約ケースの `edits` を当てる。`value` が無い項目は消す。配列の末尾は `-`。 */
function edit(document: unknown, edits: Edit[]): void {
  for (const item of edits) {
    const tokens = item.path.split("/").slice(1);
    const key = tokens.pop()!;
    let parent = document as Record<string, unknown> | unknown[];
    for (const token of tokens)
      parent = (parent as Record<string, unknown>)[token] as typeof parent;
    if (Array.isArray(parent)) {
      if (!("value" in item)) parent.splice(Number(key), 1);
      else if (key === "-") parent.push(item.value);
      else parent[Number(key)] = item.value;
    } else if ("value" in item) parent[key] = item.value;
    else {
      expect(key in parent).toBe(true);
      delete parent[key];
    }
  }
}

it.each(
  cases as {
    name: string;
    edits: Edit[];
    valid: boolean;
    error?: string;
    screens?: number;
    equipment?: string[][];
    contents?: unknown[];
    navTargets?: (string | null)[][];
    pageLists?: string[][][];
    eventTitles?: unknown[][];
  }[],
)(
  "screen template contract: $name",
  ({
    edits,
    valid,
    error,
    screens,
    equipment,
    contents,
    navTargets,
    pageLists,
    eventTitles,
  }) => {
    const input = structuredClone(sample) as unknown;
    edit(input, edits);
    const json = JSON.stringify(input);
    if (!valid) {
      if (error) expect(() => parseProject(json)).toThrow(error);
      else expect(() => parseProject(json)).toThrow();
      return;
    }
    const project = parseProject(json);
    // 返るのは保存した形（ひな形と表の行）。
    expect(project).toEqual(input);
    const runtime = expandProject(project);
    expect(runtime.screens).toHaveLength(screens!);
    if (equipment)
      expect(runtime.screens.map(screenEquipmentIds)).toEqual(equipment);
    if (pageLists)
      expect(
        runtime.screens.map((screen) =>
          screen.objects.flatMap(({ shape }) =>
            shape.type === "pageList" ? [shape.screenIds] : [],
          ),
        ),
      ).toEqual(pageLists);
    if (eventTitles)
      expect(
        runtime.screens.map((screen) =>
          screen.objects.flatMap(({ shape }) =>
            shape.type === "eventList" ? [shape.title] : [],
          ),
        ),
      ).toEqual(eventTitles);
    if (navTargets)
      expect(
        runtime.screens.map((screen) =>
          screen.objects.flatMap(({ shape }) =>
            shape.type !== "navButton"
              ? []
              : [
                  shape.target?.kind === "screen"
                    ? shape.target.screenId
                    : null,
                ],
          ),
        ),
      ).toEqual(navTargets);
    // ページの部品の数、グループごとの部品の数、配管の接続の端の数。
    if (contents)
      expect(
        runtime.screens.map((screen) => ({
          objects: screen.objects.length,
          groups: screen.groups.map((group) => group.memberIds.length),
          connections: screen.objects.reduce(
            (count, { shape }) =>
              count +
              (shape.type === "polyline"
                ? Object.keys(shape.connections ?? {}).length
                : 0),
            0,
          ),
        })),
      ).toEqual(contents);
    // 展開後の Project は、ひな形の無い普通の Project として読める（Runtime の
    // 読取りの session と host は展開後を読み直す）。
    expect(parseProject(JSON.stringify(runtime))).toEqual(runtime);
    expect(parseProject(serializeProject(project))).toEqual(project);
  },
);

describe("expandProject", () => {
  const project = parseProject(JSON.stringify(sample));

  it("gives the result shared with Rust", () => {
    const runtime = expandProject(project);
    expect(runtime).toEqual(expanded);
    expect(runtime.screens.some((screen) => screen.template)).toBe(false);
    // 展開後の Project は、ひな形の無い普通の Project として読める。
    const plain = parseProject(JSON.stringify(runtime));
    expect(expandProject(plain)).toBe(plain);
  });

  it("does not change the saved Project", () => {
    const before = structuredClone(project);
    expandProject(project);
    expect(project).toEqual(before);
  });

  it("returns a Project without templates as it is", () => {
    const plain: Project = {
      ...project,
      screens: project.screens.filter((screen) => !screen.template),
    };
    plain.screens = plain.screens.map((screen) => ({
      ...screen,
      objects: screen.objects.filter(
        (object) => object.shape.type !== "navButton",
      ),
    }));
    expect(expandProject(plain)).toBe(plain);
  });

  it("lists the tags of every page with the page's name", () => {
    const usages = bindingReferences(expandProject(project)).flatMap((row) =>
      row.usages.map((usage) => `${usage.screenName} ${row.externalName}`),
    );
    expect(usages.sort()).toEqual([
      "分析装置 1号機 LINE1.AN1.PV",
      "分析装置 1号機 LINE1.AN1.RUN",
      "分析装置 2号機 LINE1.AN2.PV",
      "分析装置 2号機 LINE1.AN2.RUN",
      "分析装置 3号機 LINE1.AN3.PV",
      "分析装置 3号機 LINE1.AN3.RUN",
    ]);
  });
});

describe("deriveTemplateId", () => {
  it("keeps the UUIDv7 form and differs by row and source", () => {
    const rows = [
      "019c0536-0000-7000-8000-000000000101",
      "019c0536-0000-7000-8000-000000000102",
    ];
    const ids = [
      "019c0536-0000-7000-8000-000000000031",
      "019c0536-0000-7000-8000-000000000032",
    ];
    const seen = new Set<string>();
    for (const row of rows)
      for (const id of ids) {
        const derived = deriveTemplateId(row, id);
        expect(derived).toMatch(
          /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u,
        );
        seen.add(derived);
      }
    expect(seen.size).toBe(4);
  });
});

describe("substituteTemplateText", () => {
  const lookup = (name: string, locale?: string) =>
    name === "name" ? (locale === "en" ? "No. 1" : "1号機") : undefined;

  it.each([
    ["分析装置 {name}", undefined, "分析装置 1号機"],
    ["Analyzer {name}", "en", "Analyzer No. 1"],
    ["{name}{name}", undefined, "1号機1号機"],
    ["{{name}}", undefined, "{name}"],
    ["{{{name}}}", undefined, "{1号機}"],
    ["書式 {{0.0}}", undefined, "書式 {0.0}"],
    ["引数なし", undefined, "引数なし"],
    ["", undefined, ""],
  ])("%s", (text, locale, expected) => {
    expect(substituteTemplateText(text, lookup, locale)).toBe(expected);
  });

  it.each(["{name", "name}", "{na{me}", "}{", "{{name}"])(
    "rejects %s",
    (text) => {
      expect(() => substituteTemplateText(text, lookup)).toThrow("対応");
    },
  );

  it("does not replace inside a value", () => {
    expect(substituteTemplateText("{name}", () => "{name}")).toBe("{name}");
  });
});

describe("read presentation of a Project with a template", () => {
  // host（Rust）は展開後のタグを読んで返す。session も展開後の名前で照らす。
  const update = (names: string[]) => {
    const { projectId, projectRevision } = sample.manifest;
    const section = {
      projectId,
      projectRevision,
      connection: "unbound",
      lastError: null,
      metadataReady: true,
    };
    return {
      sequence: 1,
      sdkGeneration: 1,
      hub: null,
      text: {
        ...section,
        readings: Object.fromEntries(
          names.map((name) => [name, { state: "unresolved" }]),
        ),
        provenance: {},
      },
      slots: { ...section, slots: [] },
    };
  };
  const pages = [1, 2, 3].flatMap((unit) => [
    `LINE1.AN${unit}.RUN`,
    `LINE1.AN${unit}.PV`,
  ]);

  it("accepts the tags of the pages and gives them to the saved Project", () => {
    const project = parseProject(JSON.stringify(sample));
    const session = createReadPresentationSession(project);
    expect(session.receive(session.token, update(pages)).accepted).toBe(true);
    const context = readPresentationContext(project, session.frame);
    expect(context.readings.get("LINE1.AN2.PV")).toEqual({
      state: "unresolved",
    });
  });

  it("rejects the names as they are written in the template", () => {
    const project = parseProject(JSON.stringify(sample));
    const session = createReadPresentationSession(project);
    expect(
      session.receive(session.token, update(["{prefix}.RUN", "{prefix}.PV"]))
        .accepted,
    ).toBe(false);
  });
});
