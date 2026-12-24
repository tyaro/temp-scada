import { describe, expect, it } from "vitest";
import equipment from "../../../../../examples/read-presentation.project.json";
import example from "../../../../../examples/screen-template.project.json";
import { applyCommand } from "../editor";
import { decodeIoCsv, parseIoCsv } from "../equipment-io-csv";
import { parseProject, type Project } from "../project";
import { planTemplateCsv, templateCsv } from "./template-csv";

const load = (value: unknown) => parseProject(JSON.stringify(value));
const base = load(example);
const index = base.screens.findIndex((screen) => screen.template);
const id = (n: number) => `0199f700-0000-7000-8000-0000000000b${n}`;

/** 行の値・訳・機器を持つ、部品の無いひな形。 */
function table(): Project {
  const project = structuredClone(base);
  const screen = project.screens[index];
  screen.name = "ポンプ {no}";
  delete screen.nameTranslations;
  screen.objects = [];
  screen.groups = [];
  screen.folders = [];
  screen.template = {
    parameters: [{ name: "no" }, { name: "id" }],
    instances: [1, 2].map((n) => ({
      id: id(n),
      values: { no: `${n}`, id: `p${n}` },
      equipment: { [id(5)]: id(4 + n) },
    })),
  };
  return load({
    ...project,
    screens: [screen],
    manifest: { ...project.manifest, startScreenId: undefined },
    ...{
      equipmentTypes: equipment.equipmentTypes,
      equipment: [5, 6, 7].map((n) => ({
        ...equipment.equipment[0],
        id: id(n),
        code: `P-${n}`,
      })),
    },
  });
}
const records = (csv: string) => {
  const { text } = decodeIoCsv(new TextEncoder().encode(csv));
  const [header, ...rows] = parseIoCsv(text);
  return [header.fields, rows] as const;
};
const plan = (project: Project, csv: string) =>
  planTemplateCsv(project, project.screens[0].template!, ...records(csv));
const write = (project: Project) =>
  templateCsv(project, project.screens[0], project.screens[0].template!);
const apply = (project: Project, rows: ReturnType<typeof plan>["rows"]) =>
  applyCommand(
    project,
    { type: "import-template-rows", screenId: project.screens[0].id, rows },
    "edit",
  );

describe("ひな形の表の CSV（#536 T3）", () => {
  it("書き出した CSV を取り込んでも変わらない", () => {
    const project = table();
    const values = project.screens[0].template!.instances[0].values;
    values.no = '=1,"2"';
    values.id = "'-3";
    const csv = write(project);
    expect(csv.split("\r\n")[0]).toBe(
      "\uFEFFid,no,no@en,{id},{id}@en,機器:P-5",
    );
    expect(csv.split("\r\n")[1]).toBe(`${id(1)},"'=1,""2""",,''-3,,P-5`);
    expect(plan(project, csv)).toEqual({
      rows: [],
      added: 0,
      changed: 0,
      unchanged: 2,
      kept: 0,
      ignored: [],
      problems: [],
    });
  });
  it("id の合う行を変え、id の無い行を足し、CSV に無い行は残す", () => {
    const project = table();
    const result = plan(
      project,
      `ID,no,{id},機器：P-5,備考\n${id(2).toUpperCase()},二,p2,P-6,x\n,3,p3,P-7,\n`,
    );
    expect(result).toMatchObject({
      added: 1,
      changed: 1,
      unchanged: 0,
      kept: 1,
      ignored: ["備考"],
      problems: [],
    });
    const rows = apply(project, result.rows).screens[0].template!.instances;
    expect(rows.map((row) => [row.values.no, row.equipment])).toEqual([
      ["1", { [id(5)]: id(5) }],
      ["二", { [id(5)]: id(6) }],
      ["3", { [id(5)]: id(7) }],
    ]);
    expect(rows.slice(0, 2).map((row) => row.id)).toEqual([id(1), id(2)]);
  });
  it("無い列の値は変えない。2 行の機器の入れ替えは 1 回で通る", () => {
    const project = table();
    const result = plan(project, `id,機器:P-5\n${id(1)},P-6\n${id(2)},P-5\n`);
    const rows = apply(project, result.rows).screens[0].template!.instances;
    expect(rows.map((row) => row.values)).toEqual(
      project.screens[0].template!.instances.map((row) => row.values),
    );
    expect(rows.map((row) => row.equipment![id(5)])).toEqual([id(6), id(5)]);
  });
  it("訳の列を往復し、書いた引数の訳だけを変える", () => {
    const project = apply(
      table(),
      plan(table(), `id,no@en,{id}@en\n${id(1)},one,a\n`).rows,
    );
    const [first] = project.screens[0].template!.instances;
    expect(first.valueTranslations).toEqual({ en: { no: "one", id: "a" } });
    expect(plan(project, write(project))).toMatchObject({ unchanged: 2 });
    const cleared = apply(project, plan(project, `id,no@en\n${id(1)},\n`).rows);
    expect(cleared.screens[0].template!.instances[0].valueTranslations).toEqual(
      { en: { id: "a" } },
    );
  });
  it("欄の足りない行は断り、訳や機器の対応を消さない（#670 レビュー）", () => {
    const project = apply(
      table(),
      plan(table(), `id,no@en\n${id(1)},one\n`).rows,
    );
    const short = plan(project, `id,no,no@en,機器:P-5\n${id(1)},2\n`);
    expect(short.rows).toEqual([]);
    expect(short.problems).toEqual([
      "2 行目: 欄が足りません（見出しは 4 列、この行は 2 列）。空にする欄も、カンマは残してください",
    ]);
    // 明示した空欄は消す。見出しの無い右端の列は無くてもよい。
    const blank = plan(project, `id,no,no@en,,\n${id(1)},2,\n`);
    expect(blank.problems).toEqual([]);
    const [first] = apply(project, blank.rows).screens[0].template!.instances;
    expect(first.values.no).toBe("2");
    expect(first.valueTranslations).toBeUndefined();
    expect(first.equipment).toEqual({ [id(5)]: id(5) });
  });
  it("先頭のゼロ・長い数字・アポストロフィ・空欄を往復する", () => {
    for (const text of ["007", "12345678901234567890", "'a", "''=1", "+", ""]) {
      const project = table();
      project.screens[0].template!.instances[0].values.no = text;
      const csv = write(project);
      expect(plan(project, csv)).toMatchObject({ unchanged: 2, problems: [] });
      const { rows } = plan(table(), csv);
      expect(
        apply(table(), rows).screens[0].template!.instances[0].values.no,
      ).toBe(text);
    }
  });
  it("取り込めない理由を、行と列で示す", () => {
    const project = table();
    const problems = (csv: string) => plan(project, csv).problems.join("\n");
    expect(problems("番号,名前\n1,2\n")).toContain("この表の列がありません");
    expect(problems("id,no,no\n,1,2\n")).toContain("「no」が重複");
    expect(problems("id,機器:X-1\n,P-5\n")).toContain("台帳にありません");
    expect(problems(`id,no\n${id(9)},1\n`)).toContain(
      "2 行目: id が表にありません",
    );
    expect(problems(`id,no\n${id(1)},1\n${id(1)},2\n`)).toContain(
      "3 行目: 同じ id の行が 2 つ",
    );
    expect(problems("id,no\n,1\n")).toContain("引数「id」の列が要ります");
    expect(problems(`id,機器:P-5\n${id(1)},P-9\n`)).toContain(
      "2 行目: 機器「P-9」が台帳にありません",
    );
    expect(problems(`id,no\n${id(1)},"a\nb"\n`)).toContain("制御文字");
    expect(problems(`id,no\n${id(1)},${"a".repeat(201)}\n`)).toContain(
      "200 文字まで",
    );
    expect(problems(`id,no\n${id(1)},1,2\n`)).toContain("欄が多く");
  });
  it("機器の重なりと行の上限は、適用のときに断る", () => {
    const project = table();
    const same = plan(project, `id,機器:P-5\n${id(2)},P-5\n`);
    expect(same.problems).toEqual([]);
    expect(() => apply(project, same.rows)).toThrow("でも使っています");
    const many = plan(project, `id,no,{id}\n${",a,b\n".repeat(99)}`);
    expect(() => apply(project, many.rows)).toThrow("100");
  });
});
