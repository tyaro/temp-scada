import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import sample from "../../../../examples/instrument-faceplate.project.json";
import tableCases from "../../../../examples/table-cases.json";
import { parseProject, type Project } from "./project";
import type { EquipmentSlot } from "./equipment";
import {
  pressEnterAction,
  pressInputText,
  pressMarkKey,
  pressLatestOnSending,
  pressResultCurrent,
  pressWriteReopen,
  pressWriteKind,
  pressWriteTargets,
  type PressStage,
  type PressWriteRequest,
} from "./press-write";
import { checkOperationInput, operationRows } from "./operation";
import { slotPresentation } from "./slot-presentation";
import Renderer from "./Renderer.svelte";

// #312 W1b（docs/design/runtime/screen-write-entry.md §4.1・§5.1）。

/** 計器のサンプルの「計器の値」の値の Text に press: "write" を足したもの。 */
function pressProject(): Project {
  const raw = structuredClone(sample) as any;
  const symbol = raw.symbols.find((item: any) => item.name === "計器の値");
  const value = symbol.objects.find(
    (item: any) => item.shape.slotBinding?.slotName === "pv",
  );
  value.shape.press = "write";
  return parseProject(JSON.stringify(raw));
}
const project = pressProject();
const screen = project.screens[0];
const definition = project.symbols.find((item) => item.name === "計器の値")!;
const byCode = (code: string) =>
  project.equipment!.find((item) => item.code === code)!;
const placementOf = (code: string) =>
  screen.objects.find(
    (object) =>
      object.shape.type === "symbol" &&
      object.shape.equipmentId === byCode(code).id,
  )!;

describe("pressWriteKind", () => {
  const slot = (value: Partial<EquipmentSlot>) =>
    ({ name: "x", type: "number", direction: "read", ...value }) as never;
  it("is input for a number with write.input and buttons for bool/state with buttons", () => {
    expect(
      pressWriteKind(
        slot({ write: { label: "SV", input: { min: 0, max: 1 } } }),
      ),
    ).toBe("input");
    expect(
      pressWriteKind(
        slot({
          type: "state",
          write: { label: "M", buttons: [{ label: "A", value: 1 }] },
        }),
      ),
    ).toBe("buttons");
    expect(
      pressWriteKind(
        slot({
          type: "bool",
          write: { label: "R", buttons: [{ label: "ON", value: true }] },
        }),
      ),
    ).toBe("buttons");
  });
  it("is null without write, a number without input or a state without buttons", () => {
    expect(pressWriteKind(undefined)).toBe(null);
    expect(pressWriteKind(slot({}))).toBe(null);
    expect(
      pressWriteKind(
        slot({ write: { label: "SV", buttons: [{ label: "0", value: 0 }] } }),
      ),
    ).toBe(null);
    expect(
      pressWriteKind(
        slot({
          type: "state",
          write: { label: "M", input: { min: 0, max: 1 } },
        }),
      ),
    ).toBe(null);
  });
});

describe("pressWriteTargets", () => {
  it("targets the value Text only where the placement's slot has write", () => {
    // AO-01 の pv は write.input を持つ。TIC-01・LI-01 の pv は持たない（機器の小窓のまま）。
    const ao = pressWriteTargets(definition, byCode("AO-01").id, project);
    expect(ao).toEqual([
      expect.objectContaining({
        slotName: "pv",
        kind: "input",
        label: "出力",
        box: { x: 0, y: 0, width: 144, height: 32 },
      }),
    ]);
    expect(pressWriteTargets(definition, byCode("TIC-01").id, project)).toEqual(
      [],
    );
    expect(pressWriteTargets(definition, byCode("LI-01").id, project)).toEqual(
      [],
    );
  });
  it("leaves a Text without press, and a hidden Text, out", () => {
    const plain = parseProject(JSON.stringify(sample));
    const symbol = plain.symbols.find((item) => item.name === "計器の値")!;
    expect(pressWriteTargets(symbol, byCode("AO-01").id, plain)).toEqual([]);
    const hidden = structuredClone(definition);
    for (const child of hidden.objects) child.visible = false;
    expect(pressWriteTargets(hidden, byCode("AO-01").id, project)).toEqual([]);
  });
  it("targets a table cell with press by its box", () => {
    const table = structuredClone(
      tableCases.find(
        (item) =>
          item.name === "symbol table with slot cells, format and state colors",
      )!.object,
    ) as any;
    const cell = table.shape.cells[0].find((item: any) => item.slotBinding);
    cell.press = "write";
    cell.slotBinding = { slotName: "pv" };
    delete cell.stateColors;
    delete cell.format;
    const withTable = structuredClone(definition);
    withTable.objects = [table];
    const [target] = pressWriteTargets(withTable, byCode("AO-01").id, project);
    expect(target).toMatchObject({
      childId: table.id,
      slotName: "pv",
      kind: "input",
      cell: { row: 0 },
    });
    expect(target.key).toBe(`${table.id}:0:${target.cell!.column}`);
    expect(target.box.width).toBeGreaterThan(0);
  });
});

describe("pressWriteTargets for a switch (#312 W2b)", () => {
  /** 定義に TIC の mode（state、write.buttons は MAN・AUTO・CAS）の切替スイッチを置く。 */
  function withSwitch(direction: "row" | "column" = "row") {
    const symbol = structuredClone(definition);
    symbol.readSlots = [
      ...(symbol.readSlots ?? []),
      { name: "mode", type: "state", direction: "read" },
    ];
    symbol.objects = [
      {
        id: "0199f6ab-0000-7000-8000-0000000000aa",
        order: 50,
        x: 0,
        y: 0,
        width: 120,
        height: 30,
        rotation: 0,
        fill: "#e5e7eb",
        shape: {
          type: "switch",
          slotBinding: { slotName: "mode" },
          direction,
          style: { fontSize: 12, fontWeight: "normal" },
        },
      } as any,
    ];
    return symbol;
  }
  it("targets each button by its switchPlan box, sharing one mark key", () => {
    const targets = pressWriteTargets(
      withSwitch(),
      byCode("TIC-01").id,
      project,
    );
    expect(targets.map((target) => target.button)).toEqual([
      { index: 0, label: "MAN" },
      { index: 1, label: "AUTO" },
      { index: 2, label: "CAS" },
    ]);
    expect(targets[1]).toMatchObject({
      key: "0199f6ab-0000-7000-8000-0000000000aa#1",
      markKey: "0199f6ab-0000-7000-8000-0000000000aa",
      slotName: "mode",
      kind: "switch",
      box: { x: 40, y: 0, width: 40, height: 30 },
    });
    const column = pressWriteTargets(
      withSwitch("column"),
      byCode("TIC-01").id,
      project,
    );
    expect(column[2].box).toEqual({ x: 0, y: 20, width: 120, height: 10 });
  });
  it("leaves the placeholder switch out (the press opens the faceplate)", () => {
    // AO-01 の種別に mode は無い。隠した切替スイッチも入れない。
    expect(
      pressWriteTargets(withSwitch(), byCode("AO-01").id, project),
    ).toEqual([]);
    const hidden = withSwitch();
    hidden.objects[0].visible = false;
    expect(pressWriteTargets(hidden, byCode("TIC-01").id, project)).toEqual([]);
  });
});

describe("Renderer", () => {
  const markup = (props: { editable: boolean; press: boolean }) =>
    render(Renderer, {
      props: {
        screen,
        symbols: project.symbols,
        screens: project.screens,
        equipmentContext: project,
        editable: props.editable,
        onopenequipment: () => {},
        onpresswrite: props.press ? () => {} : undefined,
        pressMarks: {
          [pressMarkKey(
            { screenId: screen.id, objectId: placementOf("AO-01").id },
            definition.objects.find(
              (item) =>
                item.shape.type === "text" && item.shape.press === "write",
            )!.id,
          )]: "書込みは成立していません",
        },
      },
    }).body;
  it("draws the press frame only on the writable placement, with its mark", () => {
    const body = markup({ editable: false, press: true });
    expect(body.match(/data-press-write="/g)).toHaveLength(1);
    expect(body).toContain('aria-label="AO-01 出力 を書く"');
    expect(body).toContain("data-press-write-result-mark=");
    expect(body).toContain("書込みは成立していません");
    // ほかの配置は今のまま機器の小窓の入口。
    expect(body.match(/data-equipment-link=/g)).toHaveLength(5);
  });
  it("draws nothing to press in edit mode or without the opener", () => {
    for (const props of [
      { editable: true, press: true },
      { editable: false, press: false },
    ])
      expect(markup(props)).not.toContain("data-press-write=");
  });
});

describe("pressEnterAction", () => {
  const confirm = (shownAt: number): PressStage => ({
    stage: "confirm",
    choice: { input: "1" },
    expectedValue: 1,
    content: {
      equipmentName: "n",
      equipmentCode: "c",
      label: "l",
      currentText: "--",
      quality: "q",
      writeText: "1",
    },
    shownAt,
  });
  it("moves input to confirm and sends only on a fresh Enter after the confirmation", () => {
    expect(
      pressEnterAction({ stage: "input" }, { repeat: false, timeStamp: 1 }),
    ).toBe("confirm");
    expect(
      pressEnterAction(confirm(10), { repeat: false, timeStamp: 11 }),
    ).toBe("send");
    // 確認へ進めた Enter（確認の表示の前の keydown）では送らない。
    expect(pressEnterAction(confirm(10), { repeat: false, timeStamp: 9 })).toBe(
      "ignore",
    );
  });
  it("ignores a held Enter (repeat) at every stage", () => {
    for (const stage of [
      { stage: "input" },
      confirm(10),
      { stage: "sending" },
      { stage: "done" },
    ] as PressStage[])
      expect(pressEnterAction(stage, { repeat: true, timeStamp: 99 })).toBe(
        "ignore",
      );
  });
  it("does nothing while sending and asks again after a result", () => {
    expect(
      pressEnterAction({ stage: "sending" }, { repeat: false, timeStamp: 1 }),
    ).toBe("ignore");
    expect(
      pressEnterAction({ stage: "done" }, { repeat: false, timeStamp: 1 }),
    ).toBe("confirm");
  });
});

describe("the input checks shared with the faceplate", () => {
  const row = operationRows(project, byCode("AO-01").id).find(
    (item) => item.slotName === "pv",
  )!;
  const placement = { screenId: screen.id, objectId: placementOf("AO-01").id };
  it("uses the placement's decimals and the slot's range", () => {
    expect(checkOperationInput(project, placement, row, "42.5")).toMatchObject({
      ok: true,
      value: 42.5,
    });
    // scale.decimals 1 を超える桁と範囲の外は確認へ進まない。
    expect(checkOperationInput(project, placement, row, "42.55")).toEqual({
      ok: false,
      reason: "invalid_value",
    });
    expect(checkOperationInput(project, placement, row, "120")).toEqual({
      ok: false,
      reason: "out_of_range",
    });
  });
  it("fills the input with the Good number in the input's decimals", () => {
    const good = (value: number) =>
      ({
        state: "good",
        label: "Good",
        text: String(value),
        value: { type: "number", value },
        provenance: {},
      }) as never;
    expect(pressInputText(good(47.5), 1)).toBe("47.5");
    expect(pressInputText(good(47), 1)).toBe("47.0");
    expect(pressInputText(good(0.25), null)).toBe("0.25");
    expect(pressInputText(slotPresentation("unbound"), 1)).toBe("");
  });
});

describe("pressing a switch again while sending (#470 review)", () => {
  const placement = { screenId: "s", objectId: "o" };
  const press = (
    mark: string,
    buttonIndex?: number,
    epoch = 1,
  ): PressWriteRequest => ({
    equipmentId: "e",
    slotName: "run",
    placement,
    mark,
    buttonIndex,
    epoch,
  });
  it("fronts the sending popup for the same switch instead of recreating it", () => {
    const sending = press("m", 0);
    expect(pressWriteReopen(sending, sending, press("m", 1))).toBe("front");
    // 送信中でなければ、押したボタンで作り直す。
    expect(pressWriteReopen(sending, undefined, press("m", 1))).toBe("replace");
    // 別のスイッチ・別の世代・Text は従来どおり替える。
    expect(pressWriteReopen(sending, sending, press("n", 1))).toBe("replace");
    expect(pressWriteReopen(sending, sending, press("m", 1, 2))).toBe(
      "replace",
    );
    const text = press("t");
    expect(pressWriteReopen(text, text, press("t"))).toBe("replace");
  });
  it("takes a switch result only from the latest press on its mark", () => {
    const first = press("m", 0),
      second = press("m", 1);
    expect(pressResultCurrent(second, first)).toBe(false);
    expect(pressResultCurrent(second, second)).toBe(true);
    // Text は押し直しに関わらず採る（W1b）。
    expect(pressResultCurrent(press("t"), press("t"))).toBe(true);
  });
  it("advances the result generation only when a press starts sending", () => {
    const first = press("m", 0),
      second = press("m", 1);
    // 先の実行で世代が進む。
    const sent = pressLatestOnSending(undefined, first, true);
    expect(sent).toBe(first);
    // 後のボタンを押して取消（送信を始めない）しても世代は変わらず、先の結果を採る。
    expect(pressResultCurrent(sent, first)).toBe(true);
    expect(pressResultCurrent(sent, second)).toBe(false);
    // 送信の終わりでも変えない。後のボタンを実行すれば進む。
    expect(pressLatestOnSending(sent, first, false)).toBe(first);
    expect(pressLatestOnSending(sent, second, true)).toBe(second);
  });
});
