import { describe, expect, it } from "vitest";
import sample from "../../../../../../examples/symbol-text-argument.project.json" with { type: "json" };
import { applyCommand } from "../../editor";
import type { Project, ScreenObject, SymbolDefinition } from "../../project";
import { planSymbolSwap } from "../../symbol-text";
import { objectFormValues } from "../numeric-properties";
import { objectFormCommand } from "./object-form";
import { shapeLabelCommand, shapeLabelFormValues } from "./shape-label";
import {
  NEW_TEXT_ARGUMENT,
  suggestTextArgumentName,
  symbolTextCommand,
  symbolTextFields,
  symbolTextFormValues,
  textArgumentChoice,
  textArgumentFormCommand,
} from "./text-argument";

const project = sample as unknown as Project;
const definition = project.symbols[0];
const [destination, number] = definition.textArguments!;
const screen = project.screens[0];
const data = (values: Record<string, string>) => {
  const form = new FormData();
  for (const [key, value] of Object.entries(values)) form.set(key, value);
  return form;
};

describe("宣言の名前の初めの値", () => {
  it("今の文言の 1 行目を使い、重なれば番号を付ける", () => {
    expect(suggestTextArgumentName([], "  第2工程へ \r\n2 行目")).toBe(
      "第2工程へ",
    );
    expect(suggestTextArgumentName(["札", "札 2"], "札")).toBe("札 3");
    expect(suggestTextArgumentName([], "\n次")).toBe("文言");
    const long = "あ".repeat(50);
    const first = suggestTextArgumentName([], long);
    expect([...first]).toHaveLength(40);
    expect([...suggestTextArgumentName([first], long)]).toHaveLength(40);
  });
});

describe("宣言の一覧のフォーム", () => {
  const input = (rest: object) => ({
    connected: true,
    targetKey: `1:${definition.id}`,
    symbolId: definition.id,
    argumentId: undefined,
    action: "create",
    data: data({ argumentName: "工程" }),
    ...rest,
  });
  const context = { generation: 1, definition };
  it("追加と名前の変更を作り、対象が変わっていれば断る", () => {
    expect(textArgumentFormCommand(input({}), context)).toMatchObject({
      type: "add-text-argument",
      symbolId: definition.id,
      name: "工程",
    });
    expect(
      textArgumentFormCommand(
        input({ action: "update", argumentId: number.id }),
        context,
      ),
    ).toEqual({
      type: "rename-text-argument",
      symbolId: definition.id,
      argumentId: number.id,
      name: "工程",
    });
    for (const rest of [
      { connected: false },
      { targetKey: `2:${definition.id}` },
      { symbolId: "other" },
      { action: "update", argumentId: "gone" },
    ])
      expect(() => textArgumentFormCommand(input(rest), context)).toThrow();
  });
});

describe("文字への付け外し", () => {
  const text = definition.objects.find(({ shape }) => shape.type === "text")!;
  const box = definition.objects.find(
    ({ shape }) => shape.type === "rectangle",
  )!;
  const textPatch = (object: ScreenObject, change: Record<string, string>) =>
    (
      objectFormCommand(
        data({ ...objectFormValues(object, true), ...change }),
        {
          screenId: definition.id,
          definition: true,
          selected: object,
        },
      ) as { patch: Record<string, unknown> }
    ).patch;
  it("Text の表示元: 変えなければ何も送らず、付け替え・外す・作るを送る", () => {
    expect(textPatch(text, {})).not.toHaveProperty("textArgument");
    expect(textPatch(text, {}).slotBinding).toBeNull();
    expect(
      textPatch(text, { slotName: textArgumentChoice(destination.id) }),
    ).toMatchObject({
      textArgument: { argumentId: destination.id },
      slotBinding: null,
      equipmentProperty: null,
      press: null,
    });
    expect(textPatch(text, { slotName: "" }).textArgument).toBeNull();
    expect(textPatch(text, { slotName: "@name" })).toMatchObject({
      textArgument: null,
      equipmentProperty: { field: "name" },
    });
    expect(
      textPatch(text, {
        slotName: NEW_TEXT_ARGUMENT,
        textArgumentName: "追番",
      }).textArgument,
    ).toEqual({ argumentId: expect.any(String), create: "追番" });
  });
  it("図形の文字も同じで、文言が無いときは断る", () => {
    const patch = (object: ScreenObject, change: Record<string, string>) =>
      (
        shapeLabelCommand(
          {
            data: data({
              ...shapeLabelFormValues(object, "#ffffff"),
              ...change,
            }),
            objectId: object.id,
            targetKey: `1:${definition.id}:true`,
          },
          {
            generation: 1,
            screenId: definition.id,
            definition: true,
            selected: object,
            background: "#ffffff",
          },
        ) as { patch: Record<string, unknown> }
      ).patch;
    expect(patch(box, {})).not.toHaveProperty("textArgument");
    expect(patch(box, { labelArgument: "" }).textArgument).toBeNull();
    expect(
      patch(box, { labelArgument: textArgumentChoice(number.id) }).textArgument,
    ).toEqual({ argumentId: number.id });
    expect(patch(box, { labelText: "" })).toEqual({ label: null });
    const plain = structuredClone(box);
    if (plain.shape.type === "rectangle") delete plain.shape.label;
    expect(() =>
      patch(plain, { labelArgument: textArgumentChoice(number.id) }),
    ).toThrow("既定の文言を入力");
  });
});

describe("配置の値", () => {
  const command = (
    object: ScreenObject,
    change: Record<string, string>,
    from: Project = project,
  ) =>
    symbolTextCommand(
      {
        data: data({
          ...symbolTextFormValues(object, symbolTextFields(from, object)),
          ...change,
        }),
        objectId: object.id,
        targetKey: `1:${screen.id}`,
        symbolId: definition.id,
      },
      {
        project: from,
        generation: 1,
        screenId: screen.id,
        definition: false,
        selected: object,
      },
    );
  const [plain, translated, , blank] = screen.objects;
  it("既定・値・空の値を区別して、変えた宣言だけを送る", () => {
    expect(
      symbolTextFormValues(blank, symbolTextFields(project, blank)),
    ).toEqual({
      [`mode:${destination.id}`]: "value",
      [`text:${destination.id}`]: "第3工程へ",
      [`translation:${destination.id}`]: "To process 3",
      [`mode:${number.id}`]: "value",
      [`text:${number.id}`]: "",
      [`translation:${number.id}`]: "",
    });
    expect(command(blank, {}).patch.textValues).toEqual({});
    expect(
      command(plain, {
        [`mode:${number.id}`]: "value",
        [`text:${number.id}`]: "",
      }).patch.textValues,
    ).toEqual({ [number.id]: { text: "", translatedText: "" } });
    expect(
      command(translated, {
        [`mode:${destination.id}`]: "default",
        [`text:${destination.id}`]: "",
        [`translation:${destination.id}`]: "",
      }).patch.textValues,
    ).toEqual({ [destination.id]: null });
  });
  it("訳だけの入力と、替わった対象は断る", () => {
    expect(() =>
      command(plain, { [`translation:${number.id}`]: "No. 9" }),
    ).toThrow("「番号」の訳");
    expect(() =>
      symbolTextCommand(
        {
          data: data({}),
          objectId: plain.id,
          targetKey: `1:${screen.id}`,
          symbolId: "other",
        },
        {
          project,
          generation: 1,
          screenId: screen.id,
          definition: false,
          selected: plain,
        },
      ),
    ).toThrow("適用先が変更");
  });
  it("使われていない宣言は、値が残っている配置にだけ欄を出す", () => {
    const next = structuredClone(project);
    const text = next.symbols[0].objects.find(
      ({ shape }) => shape.type === "text",
    )!;
    if (text.shape.type === "text") delete text.shape.textArgument;
    expect(symbolTextFields(next, plain).map(({ name }) => name)).toEqual([
      "行き先",
    ]);
    expect(symbolTextFields(next, translated)).toMatchObject([
      { name: "行き先", used: true, defaultText: "行き先" },
      { name: "番号", used: false, defaultText: "" },
    ]);
  });
});

describe("差し替え", () => {
  const other: SymbolDefinition = {
    ...structuredClone(definition),
    id: "0199ff45-0000-7000-8000-0000000000b0",
    name: "別の札",
    textArguments: [{ id: destination.id, name: "行き先" }],
    objects: [
      {
        ...structuredClone(definition.objects[0]),
        id: "0199ff45-0000-7000-8000-0000000000b1",
      },
    ],
  };
  const next: Project = { ...project, symbols: [definition, other] };
  const object = screen.objects[1];
  const command = (symbolSwap?: string) =>
    objectFormCommand(
      data({ ...objectFormValues(object, false), symbolId: other.id }),
      {
        screenId: screen.id,
        definition: false,
        selected: object,
        symbolSwap,
      },
    );
  it("確かめた計画があれば、そのまま渡して差し替える", () => {
    const plan = planSymbolSwap(next, object, other.id)!;
    expect(() => applyCommand(next, command(), "edit")).toThrow(
      "消える文言を確かめて",
    );
    const swapped = applyCommand(next, command(JSON.stringify(plan)), "edit");
    expect(swapped.screens[0].objects[1].shape).toMatchObject({
      symbolId: other.id,
      textValues: { [destination.id]: { text: "第2工程へ" } },
    });
    const stale = { ...plan, to: definition.id };
    expect(command(JSON.stringify(stale))).toEqual(command());
  });
});
