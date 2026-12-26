import { describe, expect, it } from "vitest";
import sample from "../../../../../examples/process.project.json";
import type { AlarmDefinition } from "../alarms";
import { applyCommand } from "../editor";
import { parseIoCsv } from "../equipment-io-csv";
import { parseProject, type Project } from "../project";
import { alarmCsv, MAX_ALARM_CSV_BYTES, planAlarmCsv } from "./alarm-csv";

const base = parseProject(JSON.stringify(sample));
const [t01, p01] = base.alarms!.definitions;
const withAlarms = (definitions: AlarmDefinition[]): Project => ({
  ...base,
  alarms: { definitions },
});
type Tags = Parameters<typeof planAlarmCsv>[3];
const plan = (project: Project, text: string, tags?: Tags) => {
  const [header, ...records] = parseIoCsv(text.replace(/^\uFEFF/, ""));
  return planAlarmCsv(project, header.fields, records, tags);
};
const run = (project: Project, text: string) => {
  const result = plan(project, text);
  expect(result.problems).toEqual([]);
  return applyCommand(
    project,
    { type: "import-alarm-definitions", definitions: result.definitions },
    "edit",
  );
};

const labelled: Project = {
  ...base,
  alarms: {
    classes: [
      { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
      { key: "process", name: "工程", severity: "low", ackMode: "none" },
      {
        key: "old",
        name: "旧",
        severity: "low",
        ackMode: "none",
        retired: true,
      },
    ],
    labelKeys: [
      { key: "area", name: "エリア" },
      { key: "line", name: "area" },
      { key: "gone", name: "廃止", retired: true },
    ],
    definitions: [{ ...p01, labels: { class: "major", area: "=A棟" } }, t01],
  },
};

describe("種別と区分の列（#480 L3b）", () => {
  it("キーに名前を添えて書き出し、そのまま取り込むと同じになる", () => {
    const text = alarmCsv(labelled);
    const [header, first, second] = parseIoCsv(text.replace(/^\uFEFF/, ""));
    expect(header.fields.slice(-3)).toEqual([
      "種別",
      "区分:area（エリア）",
      "区分:line（area）",
    ]);
    expect(first.fields.slice(-3)).toEqual(["major（重故障）", "'=A棟", ""]);
    expect(second.fields.slice(-3)).toEqual(["", "", ""]);
    expect(plan(labelled, text)).toMatchObject({
      unchanged: 2,
      changed: [],
      notes: [],
      problems: [],
    });
    // 作っていない Project の書き出しには、列が無い。
    expect(alarmCsv(base)).not.toMatch(/種別|区分/);
  });

  it("キーだけで照合し、空のセルは値を外し、差分はキーと名前で示す", () => {
    const text = `id,種別,区分：AREA,区分:line(area)\n${p01.id},process,,L1\n`;
    const result = plan(labelled, text);
    expect(result.problems).toEqual([]);
    expect(result.changed).toEqual([
      {
        name: p01.name,
        fields: [
          { label: "種別", from: "major（重故障）", to: "process（工程）" },
          { label: "区分:area（エリア）", from: "=A棟", to: "" },
          { label: "区分:line（area）", from: "", to: "L1" },
        ],
      },
    ]);
    // 直す警報の重要度と ACK は、種別を変えても今の値のまま。
    expect(run(labelled, text).alarms!.definitions[0]).toEqual({
      ...p01,
      labels: { class: "process", line: "L1" },
    });
    expect(
      run(labelled, `id,種別,区分:area\n${p01.id},,\n`).alarms!.definitions[0],
    ).toEqual(p01);
  });

  it("足す警報で省いた重要度と ACK は、種別の標準になる", () => {
    const add = (head: string, cells: string) =>
      plan(labelled, `名前,種類,タグ,種別${head}\n新規,bit,X,process${cells}\n`)
        .definitions[0];
    expect(add("", "")).toMatchObject({ severity: "low", ackMode: "none" });
    expect(add(",重要度,ACK", ",中,必要")).toMatchObject({
      severity: "medium",
    });
    expect(add(",重要度,ACK", ",中,必要")).not.toHaveProperty("ackMode");
  });

  it("種別の標準で ACK が不要になる警報に、自動 ACK の指定があれば誤りにする", () => {
    const silent = structuredClone(labelled);
    silent.alarms!.classes!.push({
      key: "sound",
      name: "音だけ",
      severity: "low",
      ackMode: "noneWithSound",
    });
    const add = (alarmClass: string, head = "", cell = "") =>
      plan(
        silent,
        `名前,種類,タグ,種別,ブザー停止で自動 ACK${head}\n新規,bit,X,${alarmClass},する${cell}\n`,
      );
    for (const key of ["process", "sound"])
      expect(add(key).problems).toEqual([
        "2 行目: 「ブザー停止で自動 ACK」は、ACK が要る警報だけで「する」にできます",
      ]);
    // ACK が要る種別と、ACK を明示した（空は「必要」）行は通す。
    for (const result of [
      add("major"),
      add("process", ",ACK", ",必要"),
      add("sound", ",ACK", ","),
    ]) {
      expect(result.problems).toEqual([]);
      expect(result.definitions[0].ackOnSilence).toBe(true);
      expect(result.definitions[0]).not.toHaveProperty("ackMode");
    }
  });

  it("添えた名前が今と違えば知らせ、取り込みは止めない", () => {
    const result = plan(
      labelled,
      `id,種別,区分:area（棟）\n${p01.id},major（故障）,B\n${t01.id},major（故障）,B\n`,
    );
    expect(result.problems).toEqual([]);
    expect(result.notes).toEqual([
      "区分「area」の名前は、CSV では「棟」、今は「エリア」です",
      "種別「major」の名前は、CSV では「故障」、今は「重故障」です",
    ]);
  });

  it("名前だけ・無いキー・使わない項目は誤りにする", () => {
    const heading = (text: string) =>
      plan(labelled, `id,${text}\n${p01.id},x\n`).problems;
    expect(heading("区分:エリア")[0]).toContain("キーの区分がありません");
    expect(heading("区分:gone")[0]).toContain("使わない区分です");
    expect(heading("区分:area,区分:area（エリア）")).toEqual([
      "見出し「区分:area（エリア）」が重複しています",
    ]);
    const cell = (text: string, project = labelled) =>
      plan(project, `id,種別\n${p01.id},${text}\n`).problems;
    expect(cell("重故障")[0]).toContain("2 行目: 「種別」の「重故障」のキー");
    expect(cell("old")).toEqual([
      "2 行目: 「種別」の「old」は、使わない種別です",
    ]);
    // 種別を作っていない Project でも、値があれば黙って捨てない。
    expect(cell("major", base)[0]).toContain("先に「種別・表・区分」で足して");
    expect(cell("", base)).toEqual([]);
  });
});

describe("警報の定義の CSV", () => {
  it("種別と区分の列が無くても、取り込みで今の値を残す", () => {
    const labels = { class: "major", area: "A棟" };
    const project: Project = {
      ...base,
      alarms: {
        classes: [
          { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
        ],
        labelKeys: [{ key: "area", name: "エリア" }],
        definitions: [{ ...t01, labels }, p01],
      },
    };
    const next = run(project, `id,名前\n${t01.id},新しい名前`);
    expect(next.alarms).toEqual({
      ...project.alarms,
      definitions: [{ ...t01, name: "新しい名前", labels }, p01],
    });
  });
  it("書き出した CSV をそのまま取り込むと、すべて同じになる", () => {
    const all: AlarmDefinition[] = [
      t01,
      p01,
      {
        id: "0199f6a1-0000-7000-8000-000000000103",
        name: '=1+1, "引用"',
        nameTranslations: { en: "-Alarm" },
        enabled: false,
        source: { kind: "bit", tag: " @Tag ", activeWhen: true },
        severity: "high",
        message: "'=x",
        messageTranslations: { en: "+stop" },
        onDelayMs: 0,
        offDelayMs: 600000,
        ackMode: "autoOnReturn",
        ackOnSilence: true,
      },
      {
        id: "0199f6a1-0000-7000-8000-000000000104",
        name: "音だけ",
        enabled: true,
        source: {
          kind: "threshold",
          tag: "A.B",
          limits: {
            ll: {
              value: -1.5e-7,
              severity: "low",
              message: "低",
              messageTranslations: { en: "low" },
            },
          },
          deadband: 0,
        },
        ackMode: "noneWithSound",
      },
    ];
    const text = alarmCsv(withAlarms(all));
    expect(plan(withAlarms(all), text)).toEqual({
      definitions: [],
      added: [],
      changed: [],
      unchanged: 4,
      kept: 0,
      ignored: [],
      notes: [],
      problems: [],
    });
    // 別の Project へは、id を空にすれば同じ内容で足せる。
    const [header, ...records] = parseIoCsv(text.replace(/^\uFEFF/, ""));
    const copied = planAlarmCsv(
      withAlarms([]),
      header.fields,
      records.map((row) => ({ ...row, fields: ["", ...row.fields.slice(1)] })),
    );
    expect(copied.problems).toEqual([]);
    expect(copied.definitions).toEqual(all.map((row) => ({ ...row, id: "" })));
  });

  it("変わる欄を示し、足した定義には新しい id を付け、CSV に無い定義は残す", () => {
    const text = `id,名前,種類,タグ,重要度,H の値,HH の値\n${t01.id},,しきい値,${t01.source.tag},,75,80\n`;
    expect(plan(base, text).problems).toEqual([
      "2 行目: 警報の名前を入力してください",
    ]);
    const ok = `id,名前,種類,タグ,重要度,H の値\n${t01.id},T-01 温度,しきい値,${t01.source.tag},,75\n,新規,bit,X.Y,高,\n`;
    const result = plan(base, ok);
    expect(result.changed).toEqual([
      {
        name: "T-01 温度",
        fields: [{ label: "H の値", from: "70", to: "75" }],
      },
    ]);
    expect(result.added).toEqual([{ name: "新規", fields: [] }]);
    expect(result.kept).toBe(1);
    const next = run(base, ok).alarms!.definitions;
    expect(next).toHaveLength(3);
    expect(next[0]).toEqual({
      ...t01,
      source: {
        ...t01.source,
        limits: {
          ...(t01.source.kind === "threshold" ? t01.source.limits : {}),
          h: { value: 75, severity: "medium" },
        },
      },
    });
    expect(next[1]).toEqual(p01);
    expect(next[2]).toEqual({
      id: expect.stringMatching(/^[0-9a-f-]{36}$/),
      name: "新規",
      enabled: true,
      source: { kind: "bit", tag: "X.Y", activeWhen: true },
      severity: "high",
    });
  });

  it("既定の言語が違う Project の CSV は、原文と訳が逆になるので拒む", () => {
    const localized = (locale: "ja" | "en"): Project => {
      const other = locale === "ja" ? "en" : "ja";
      return {
        ...withAlarms([
          {
            ...p01,
            name: `${locale} 名`,
            nameTranslations: { [other]: other },
          },
        ]),
        localization: { defaultLocale: locale, locales: ["ja", "en"] },
      };
    };
    for (const [from, to] of [
      ["ja", "en"],
      ["en", "ja"],
    ] as const) {
      const text = alarmCsv(localized(from));
      // id を空にして別の Project へ足すときも、同じ Project の既定の言語を変えたときも同じ。
      for (const csv of [text, text.replace(p01.id, "")]) {
        const result = plan(localized(to), csv);
        expect(result.definitions).toEqual([]);
        expect(result.ignored).toEqual([]);
        expect(result.problems).toHaveLength(1);
        expect(result.problems[0]).toContain(
          `見出し「名前@${to}」「メッセージ@${to}」「HH のメッセージ@${to}」`,
        );
      }
      // 案内のとおり見出しを入れ替えれば、訳の対応を保って取り込める。
      const moved = plan(
        localized(to),
        `id,名前@${from},名前,種類,タグ,重要度\n,原文,訳,bit,X,高\n`,
      );
      expect(moved.problems).toEqual([]);
      expect(moved.definitions[0]).toMatchObject({
        name: "訳",
        nameTranslations: { [from]: "原文" },
      });
    }
  });

  it("件数と文字数の上限まで使った書き出しも、取り込める大きさに収まる", () => {
    const long = (count: number) => "𠮷".repeat(count);
    const limit = (value: number) => ({
      value,
      severity: "high" as const,
      message: long(200),
      messageTranslations: { en: long(200) },
    });
    const text = alarmCsv(
      withAlarms(
        Array.from({ length: 1000 }, (_, n) => ({
          id: `0199f6a1-0000-7000-8000-${String(n).padStart(12, "0")}`,
          name: `${n}${long(96)}`,
          nameTranslations: { en: long(100) },
          enabled: true,
          source: {
            kind: "threshold" as const,
            tag: long(1024),
            limits: { hh: limit(4), h: limit(3), l: limit(2), ll: limit(1) },
          },
        })),
      ),
    );
    const { byteLength } = new TextEncoder().encode(text);
    expect(byteLength).toBeGreaterThan(10 * 1024 * 1024);
    expect(byteLength).toBeLessThan(MAX_ALARM_CSV_BYTES);
  });

  it("id の無い行は名前で同じ警報を探す", () => {
    const result = plan(base, "名前,有効\nP-01 停止,無効\n");
    expect(result.definitions).toEqual([{ ...p01, enabled: false }]);
    expect(result.added).toEqual([]);
  });

  it("名前の入れ替えは通し、重なりは行番号で示す", () => {
    const swap = `id,名前\n${t01.id},${p01.name}\n${p01.id},${t01.name}\n`;
    expect(run(base, swap).alarms!.definitions.map((row) => row.name)).toEqual([
      p01.name,
      t01.name,
    ]);
    expect(plan(base, `id,名前\n${t01.id},${p01.name}\n`).problems).toEqual([
      "2 行目: 名前「P-01 停止」がほかの警報と重なります",
    ]);
  });

  it("誤りのある行を、行番号と理由ですべて示す", () => {
    const head =
      "id,名前,種類,有効,タグ,発生の条件,重要度,H の値,H の重要度,L の値,L の重要度,発生の遅延（ms）";
    const { problems } = plan(
      base,
      [
        head,
        ",a,bit,有効,T,ON,最高,,,,,",
        ",b,bit,有効,T,ON,高,5,,,,",
        ",c,しきい値,有効,T,,,1,高,2,低,",
        ",d,しきい値,有効,T,,,x,高,,,",
        ",e,しきい値,有効,T,,,1,,,,",
        ",f,,有効,T,,,,,,,",
        ",g,bit,有効,T,ON,高,,,,,1.5",
        "0199f6a1-0000-7000-8000-0000000009ff,h,bit,有効,T,ON,高,,,,,",
        ",i,bit",
        ",j,bit,,,ON,高,,,,,",
        ",k,bit,有効,T,ON,高,,,,,",
        ",k,bit,有効,T,ON,高,,,,,",
      ].join("\n"),
    );
    expect(problems).toEqual([
      "2 行目: 「重要度」の「最高」は使えません（高・中・低）",
      "3 行目: 「H の値」は bit の警報では使いません。空にしてください",
      "4 行目: 警報の限界は HH ≥ H > L ≥ LL の順にしてください",
      "5 行目: H の値は数で入力してください",
      "6 行目: 「H の重要度」を入れてください",
      "7 行目: 「種類」（bit・しきい値）を入れてください",
      "8 行目: 発生の遅延は 0〜600000 ms の整数にしてください",
      expect.stringMatching(/^9 行目: id がこの Project にありません/),
      "10 行目: 欄が足りません（見出しは 12 列、この行は 3 列）。空にする欄も、カンマは残してください",
      "11 行目: 「有効」を入れてください",
      "12 行目: 名前「k」がほかの警報と重なります",
      "13 行目: 名前「k」がほかの警報と重なります",
    ]);
  });

  it("同じ警報の行の重なり・見出しの誤り・件数の上限を示す", () => {
    expect(plan(base, `id,名前\n${t01.id},a\n${t01.id},b\n`).problems).toEqual([
      "3 行目: 警報「T-01 温度」の行が 2 つあります",
    ]);
    expect(plan(base, "名前,名前\na,b\n").problems).toEqual([
      "見出し「名前」が重複しています",
    ]);
    expect(plan(base, "x\n1\n").problems[0]).toContain(
      "「id」か「名前」の列が要ります",
    );
    const rows = Array.from({ length: 999 }, (_, n) => `n${n},bit,T,高`);
    expect(
      plan(base, `名前,種類,タグ,重要度\n${rows.join("\n")}\n`).problems,
    ).toEqual([
      "取り込むと警報の定義が 1001 件になります。1000 件までにしてください",
    ]);
  });

  it("タグの型は、足す・変わる警報だけ確かめる", () => {
    const tags = [
      { externalName: t01.source.tag, type: "f32" },
      { externalName: p01.source.tag, type: "i16" },
    ];
    expect(plan(base, alarmCsv(base), tags).problems).toEqual([]);
    expect(plan(base, `id,名前\n${p01.id},x\n`, tags).problems).toEqual([
      "2 行目: bit の警報には bit 型のタグを指定してください",
    ]);
  });

  it("ACK が不要の警報では、ブザー停止で自動 ACK を選べない", () => {
    expect(
      plan(
        base,
        `id,名前,ACK,ブザー停止で自動 ACK\n${p01.id},${p01.name},不要(無音),する\n`,
      ).problems,
    ).toEqual([
      "2 行目: 「ブザー停止で自動 ACK」は、ACK が要る警報だけで「する」にできます",
    ]);
  });
});
