import { expect, it, vi } from "vitest";
import demo from "../../../../examples/demo-water.project.json";
import inputCases from "../../../../examples/operation-input-cases.json";
import type { SlotType } from "./equipment";
import { parseProject, type Project } from "./project";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import {
  buildOperationRequest,
  confirmationBinding,
  confirmationContent,
  confirmationStale,
  hubBinding,
  inputDecimals,
  operationRows,
  outcomeText,
  parseOperationInput,
  reasonText,
  selectedButtonIndex,
  stepOperationInput,
  writeConditionMet,
  SENDING_TEXT,
  UNRECORDED_TEXT,
  type OperationView,
} from "./operation";

const SCREEN = "0199d301-0000-7000-8000-000000000001";
const PLACEMENT = "0199d301-0000-7000-8000-000000000047";
const PUMP = "0199d301-0000-7000-8000-000000000022";

/** The demo Project with the same write slots as the host tests (O2b-2a). */
function project(): Project {
  const doc = structuredClone(demo) as unknown as Project;
  const pump = doc.equipment!.find((item) => item.id === PUMP)!;
  const kind = doc.equipmentTypes!.find((item) => item.id === pump.typeId)!;
  kind.slots.push(
    {
      name: "command",
      type: "bool",
      direction: "read",
      write: {
        label: "運転指令",
        buttons: [
          { label: "運転", value: true },
          { label: "停止", value: false },
        ],
      },
    },
    {
      name: "speedSp",
      type: "number",
      direction: "read",
      write: {
        label: "回転数 設定",
        input: { min: 0, max: 60 },
        buttons: [{ label: "停止", value: -1 }],
      },
    },
  );
  pump.bindings.push(
    { slotName: "command", externalName: "WWT.P101.Command" },
    { slotName: "speedSp", externalName: "WWT.P101.SpeedSp" },
  );
  return parseProject(JSON.stringify(doc));
}

it("lists the write slots of the equipment type in slot order", () => {
  const rows = operationRows(project(), PUMP);
  expect(rows).toEqual([
    {
      slotName: "command",
      slotType: "bool",
      label: "運転指令",
      buttons: [
        { index: 0, label: "運転", value: true },
        { index: 1, label: "停止", value: false },
      ],
      input: null,
      when: null,
    },
    {
      slotName: "speedSp",
      slotType: "number",
      label: "回転数 設定",
      buttons: [{ index: 0, label: "停止", value: -1 }],
      input: { min: 0, max: 60 },
      when: null,
    },
  ]);
  expect(operationRows(project(), "missing")).toEqual([]);
});

it("limits the input decimals by the largest format of the Symbol texts showing the slot", () => {
  const doc = project();
  const placement = doc.screens
    .find((screen) => screen.id === SCREEN)!
    .objects.find((object) => object.id === PLACEMENT)!;
  if (placement.shape.type !== "symbol") throw new Error("symbol placement");
  const symbolId = placement.shape.symbolId;
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBeNull();
  // The same walk as the host's `slot_decimals`: any nested object that binds
  // the slot counts, a non-integral or missing `decimals` does not.
  const symbol = doc.symbols.find((item) => item.id === symbolId)!;
  (symbol as unknown as { objects: unknown[] }).objects.push(
    {
      shape: {
        type: "text",
        slotBinding: { slotName: "speedSp" },
        format: { decimals: 1 },
      },
    },
    {
      shape: {
        type: "table",
        cells: [
          [
            { slotBinding: { slotName: "speedSp" }, format: { decimals: 2 } },
            { slotBinding: { slotName: "other" }, format: { decimals: 5 } },
            { slotBinding: { slotName: "speedSp" }, format: { decimals: 1.5 } },
          ],
        ],
      },
    },
    { shape: { slotBinding: { slotName: "speedSp" }, format: { unit: "Hz" } } },
  );
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBe(2);
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "other")).toBe(5);
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "none")).toBeNull();
  expect(inputDecimals(doc, SCREEN, "missing", "speedSp")).toBeNull();
  expect(inputDecimals(doc, "missing", PLACEMENT, "speedSp")).toBeNull();
});

it("takes the input decimals from the slot's scale before the Symbol formats", () => {
  const doc = project();
  const equipment = doc.equipment!.find((item) => item.id === PUMP)!;
  const slot = doc
    .equipmentTypes!.find((type) => type.id === equipment.typeId)!
    .slots.find((item) => item.name === "speedSp")!;
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBeNull();
  slot.scale = { min: 0, max: 60, decimals: 1 };
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBe(1);
  slot.scale = { min: 0, max: 60, decimals: 0 };
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBe(0);
  // A scale without decimals leaves the Symbol formats in charge.
  slot.scale = { min: 0, max: 60 };
  expect(inputDecimals(doc, SCREEN, PLACEMENT, "speedSp")).toBeNull();
});

type InputCase = {
  name: string;
  text: string;
  slotType: SlotType;
  decimals: number | null;
  input: { min: number; max: number } | null;
  expect: { value: number; fractional: boolean } | { reason: string };
};
it.each(inputCases.inputs as InputCase[])(
  "operation input shared contract: $name",
  ({ text, slotType, decimals, input, expect: expected }) => {
    expect(parseOperationInput(text, slotType, decimals, input)).toEqual(
      "reason" in expected
        ? { ok: false, reason: expected.reason }
        : { ok: true, ...expected },
    );
  },
);

type StepCase = {
  name: string;
  text: string;
  current: number | null;
  direction: "up" | "down";
  decimals: number;
  input: { min: number; max: number; step: number };
  expect: { text: string } | { reason: string };
};
it.each(inputCases.steps as StepCase[])(
  "operation step shared contract: $name",
  ({ text, current, direction, decimals, input, expect: expected }) => {
    const result = stepOperationInput(
      text,
      current,
      direction === "up" ? 1 : -1,
      {
        min: input.min,
        max: input.max,
        step: { size: input.step, decimals },
      },
    );
    expect(result).toEqual(
      "reason" in expected
        ? { ok: false, reason: expected.reason }
        : { ok: true, text: expected.text },
    );
    // 増減で作った値は、今の入力の検査を通る。
    if (result.ok)
      expect(
        parseOperationInput(result.text, "number", decimals, input).ok,
      ).toBe(true);
  },
);

it("carries the step and scale decimals of a stepped input", () => {
  const doc = project();
  const pump = doc.equipment!.find((item) => item.id === PUMP)!;
  const kind = doc.equipmentTypes!.find((item) => item.id === pump.typeId)!;
  const slot = kind.slots.find((item) => item.name === "speedSp")!;
  slot.scale = { min: 0, max: 60, decimals: 1 };
  slot.write!.input = { min: 0, max: 60, step: 0.5 };
  expect(
    operationRows(doc, PUMP).find((row) => row.slotName === "speedSp")?.input,
  ).toEqual({ min: 0, max: 60, step: { size: 0.5, decimals: 1 } });
});

it("marks the button whose value is the Good current value", () => {
  const [command, speed] = operationRows(project(), PUMP);
  const good = (value: boolean | number) =>
    ({
      state: "good",
      label: "",
      text: String(value),
      value:
        typeof value === "boolean"
          ? { type: "bool", value }
          : { type: "number", value },
    }) as unknown as SlotPresentation;
  expect(selectedButtonIndex(command, good(true))).toBe(0);
  expect(selectedButtonIndex(command, good(false))).toBe(1);
  // 数の slot のボタン（停止の -1）はモードではない。
  expect(selectedButtonIndex(speed, good(-1))).toBeNull();
  const mode = {
    slotName: "mode",
    slotType: "state" as const,
    label: "モード",
    buttons: [
      { index: 0, label: "手動", value: 0 },
      { index: 1, label: "自動", value: 1 },
    ],
    input: null,
    when: null,
  };
  expect(selectedButtonIndex(mode, good(1))).toBe(1);
  expect(selectedButtonIndex(mode, good(2))).toBeNull();
  expect(selectedButtonIndex(command, slotPresentation("stale"))).toBeNull();
  expect(selectedButtonIndex(command, slotPresentation("bad"))).toBeNull();
});

it("builds the host request with exactly one of a button and an input", () => {
  const target = {
    projectId: "p",
    projectDigest: "d",
    screenId: SCREEN,
    objectId: PLACEMENT,
    equipmentId: PUMP,
    slotName: "speedSp",
  };
  expect(
    buildOperationRequest({
      ...target,
      choice: { input: "12.5" },
      expectedValue: 12.5,
    }),
  ).toEqual({ ...target, input: "12.5", expectedValue: 12.5 });
  const button = buildOperationRequest({
    ...target,
    slotName: "command",
    choice: { buttonIndex: 1 },
    expectedValue: false,
  });
  expect(button).toEqual({
    ...target,
    slotName: "command",
    buttonIndex: 1,
    expectedValue: false,
  });
  expect("input" in button).toBe(false);
});

it("shows the equipment, the row, the current value with its quality and the value to write", () => {
  const [command, speed] = operationRows(project(), PUMP);
  const equipment = { name: "1号ポンプ", code: "P-101" };
  const good: SlotPresentation = {
    state: "good",
    label: "Good",
    text: "true",
    value: { type: "bool", value: true },
    provenance: {} as never,
  };
  expect(
    confirmationContent(equipment, command, good, { buttonIndex: 1 }),
  ).toEqual({
    equipmentName: "1号ポンプ",
    equipmentCode: "P-101",
    label: "運転指令",
    currentText: "true",
    quality: "Good",
    writeText: "停止（false）",
  });
  expect(
    confirmationContent(equipment, speed, slotPresentation("bad"), {
      input: "12.50",
    }),
  ).toMatchObject({ currentText: "--", quality: "不良", writeText: "12.50" });
});

it("has the §5 outcome texts and fails closed on an unknown outcome", () => {
  expect(outcomeText("ok")).toBe("書込みました");
  expect(outcomeText("refused")).toBe("送っていません");
  expect(outcomeText("not_sent")).toBe("書込み先へは送られていません");
  expect(outcomeText("stopped")).toBe("この端末の書込みは停止中");
  expect(outcomeText("failed")).toBe("書込みは成立していません");
  expect(outcomeText("uncertain")).toBe(
    "書けたか分かりません。現在値を確かめてください",
  );
  expect(outcomeText("future")).toBe(outcomeText("uncertain"));
  expect(SENDING_TEXT).toBe("送信中");
  expect(UNRECORDED_TEXT).toBe(
    "結果を記録できませんでした。現在値を確かめてください",
  );
});

it("has a text for every host reason code and names an unknown code", async () => {
  // Node-only fixture IO; keep the application's browser-only type environment.
  const { readFileSync } = await vi.importActual<{
    readFileSync(path: URL, encoding: "utf8"): string;
  }>("node:fs");
  const read = (path: string) =>
    readFileSync(new URL(`../../../../${path}`, import.meta.url), "utf8");
  const reasons = /pub mod reason \{([^}]*)\}/.exec(
    read("crates/scada-host/src/operation_write.rs"),
  )![1];
  const codes = [...reasons.matchAll(/: &str = "([a-z_]+)";/g)].map(
    (match) => match[1],
  );
  const interrupted = /pub const INTERRUPTED: &str = "([a-z_]+)";/.exec(
    read("crates/scada-host/src/operation_db.rs"),
  )![1];
  expect(codes.length).toBeGreaterThan(20);
  for (const code of [...codes, interrupted])
    expect(reasonText(code), code).not.toMatch(/^不明な理由/);
  // tagclient `ErrorKind::as_str()` at the pinned banto-industrial commit.
  for (const code of [
    "invalid_secret",
    "invalid_endpoint",
    "invalid_tag_selection",
    "duplicate_binding_key",
    "duplicate_requested_external_name",
    "duplicate_catalog_external_name",
    "binding_unresolved",
    "unauthorized",
    "transport",
    "protocol_error",
    "catalog_unavailable",
    "revision_mismatch",
    "runtime_metadata_mismatch",
    "stopped",
    "write_forbidden",
    "write_unavailable",
    "write_rejected",
    "write_failed",
    "write_uncertain",
    "invalid_write_options",
    "key_revoked",
    "key_expired",
    "key_tripped",
    "key_not_found",
    "credential_rejected",
  ])
    expect(reasonText(code), code).not.toMatch(/^不明な理由/);
  // scada-server `ErrorCode::as_str()` a write through the server can end
  // with (S9b-5b): the terminal records the code as the reason.
  const serverCodes = [
    ...read("crates/scada-server/src/error.rs").matchAll(
      /Self::\w+ => "([a-z_]+)",/g,
    ),
  ].map((match) => match[1]);
  const notOfAWrite = [
    "already_running",
    "profile_corrupt",
    "listen_failed",
    "already_registered",
    "already_tagged",
    "tag_changed",
    // 段階 3 の承認の口（端末の申し込み）だけの符号。書込みの答えには来ない。
    "pairing_unknown",
    "pairing_expired",
    "pairing_refused",
    "pairing_locked",
    "pairing_busy",
    "pairing_mismatch",
    // 段階 3 A2 の端末の側だけの符号（申し込みの守りと鍵の片付け）。
    "pairing_protocol",
    "pairing_cleanup_pending",
    // 接続の設定の手での保存だけの符号（#532 Codex）。書込みの答えには来ない。
    "saved_setting_changed",
    // 申し込みの途中で権限を失ったときの、端末の側だけの符号。
    "pairing_not_permitted",
    // 警報サーバーの中継（#480 P6b-1b-2b）だけの符号。書込みの答えには来ない。
    "alarm_connection_changed",
    "alarm_key_invalid",
    "alarm_not_configured",
    "alarm_unreachable",
    "alarm_certificate_mismatch",
    "alarm_rejected",
    // 警報サーバーへのログインと ACK の中継（#480 P6b-3）だけの符号。
    "alarm_session_expired",
    "alarm_permission_denied",
    "alarm_login_failed",
    "alarm_login_locked",
    "alarm_uncertain",
    // 画面が見ていた人のセッションと host の今のセッションの食い違い（#548 オーナー）。
    "alarm_session_changed",
    // 警報の定義の適用の中継（#480 P6b-4a）だけの符号。
    "alarm_source_provisional",
    // 種別と区分のある定義の適用（#480 L2a）だけの符号。
    "alarm_labels_unsupported",
    "alarm_labels_unconfirmed",
    // 警報の訳の適用（#607 L5b）だけの符号。
    "alarm_definitions_changed",
    "alarm_translations_changed",
    // 暫定 Engine と警報の元の切替（#480 P6b-5a）だけの符号。
    "provisional_unacked_remain",
    "provisional_revert_unconfirmed",
  ];
  expect(serverCodes).toContain("hub_mismatch");
  for (const code of serverCodes.filter((c) => !notOfAWrite.includes(c)))
    expect(reasonText(code), code).not.toMatch(/^不明な理由/);
  expect(reasonText("from_the_future")).toBe("不明な理由（from_the_future）");
  expect(reasonText("toString")).toBe("不明な理由（toString）");
});

it("types the host's operation_view answer as it is on the wire", () => {
  // The JSON of the host test the_view_lists_the_write_slots_with_their_last_requests
  // (auditId is Rust Option<i64>) and of the answer without an applied Project.
  const found = {
    projectId: "p",
    projectDigest: "d",
    blocked: null,
    phase: "initializing",
    slots: [
      {
        slot: "command",
        latest: {
          id: "0199d301-0000-7000-8000-0000000000aa",
          state: "finished",
          outcome: "ok",
          reason: null,
          requestedAtMs: 1,
          finishedAtMs: 2,
          tag: "PUMP.CMD",
          value: false,
          auditId: 42,
        },
      },
      { slot: "speedSp", latest: null },
    ],
  } satisfies OperationView;
  const noProject = {
    projectId: null,
    projectDigest: null,
    blocked: "project_changed",
    phase: "initializing",
    slots: [],
  } satisfies OperationView;
  expect(typeof found.slots[0].latest?.auditId).toBe("number");
  expect(noProject.projectId).toBeNull();
});

it("reads write.when as the row's condition with the condition slot's words", () => {
  const doc = project();
  const pump = doc.equipment!.find((item) => item.id === PUMP)!;
  const kind = doc.equipmentTypes!.find((item) => item.id === pump.typeId)!;
  kind.slots.push(
    {
      name: "mode",
      type: "state",
      direction: "read",
      label: "モード",
      stateDisplay: {
        source: "value",
        rows: [
          { match: 1, text: "手動", color: "#d97706" },
          { match: 2, text: "自動", color: "#16a34a" },
          { match: 3, text: "カスケード", color: "#2563eb" },
        ],
        otherwise: { text: "不明", color: "#64748b" },
      },
    },
    { name: "ready", type: "bool", direction: "read" },
  );
  const speed = kind.slots.find((slot) => slot.name === "speedSp")!;
  speed.write!.when = { slot: "mode", values: [2, 3] };
  const command = kind.slots.find((slot) => slot.name === "command")!;
  command.write!.when = { slot: "ready", values: [true] };
  const rows = operationRows(doc, PUMP);
  const speedWhen = rows.find((row) => row.slotName === "speedSp")!.when!;
  expect(speedWhen).toEqual({
    slotName: "mode",
    slotType: "state",
    values: [2, 3],
    text: "モードが自動・カスケードのときだけ書けます",
  });
  const commandWhen = rows.find((row) => row.slotName === "command")!.when!;
  expect(commandWhen.text).toBe("readyがONのときだけ書けます");
  const good = (value: boolean | number) =>
    ({
      state: "good",
      label: "Good",
      text: String(value),
      value:
        typeof value === "boolean"
          ? { type: "bool", value }
          : { type: "number", value },
    }) as unknown as SlotPresentation;
  expect(writeConditionMet(speedWhen, good(2))).toBe(true);
  expect(writeConditionMet(speedWhen, good(3))).toBe(true);
  expect(writeConditionMet(speedWhen, good(1))).toBe(false);
  expect(writeConditionMet(speedWhen, good(true))).toBe(false);
  expect(writeConditionMet(speedWhen, slotPresentation("stale"))).toBe(false);
  expect(writeConditionMet(speedWhen, slotPresentation("unadopted"))).toBe(
    false,
  );
  expect(writeConditionMet(commandWhen, good(true))).toBe(true);
  expect(writeConditionMet(commandWhen, good(false))).toBe(false);
  expect(writeConditionMet(commandWhen, good(1))).toBe(false);
  expect(reasonText("condition_not_met")).toBe("書ける条件を満たしていません");
  expect(reasonText("batch_aborted")).toBe(
    "一括を途中で止めたので送っていません",
  );
  expect(reasonText("batch_cancelled")).toBe(
    "一括を取り消したので送っていません",
  );
});

it("explains every reason the Runtime's read through scada-server can show (PR-R3)", async () => {
  const { readFileSync } = await vi.importActual<{
    readFileSync(path: URL, encoding: "utf8"): string;
  }>("node:fs");
  const relay = readFileSync(
    new URL("../../../../crates/scada-runtime/src/relay.rs", import.meta.url),
    "utf8",
  );
  // The server's own codes when it cannot be reached or ended the read.
  const constants = [
    ...relay.matchAll(/pub const RELAY_\w+: &str = "([a-z_]+)";/g),
  ].map((match) => match[1]);
  expect(constants).toEqual(["unreachable", "server_stopped"]);
  // `hub_{link}` for the server's link to its Hub.
  const links = /"unreachable" \| "key_invalid"[^=]*=>/.exec(relay)![0];
  const hubCodes = [...links.matchAll(/"([a-z_]+)"/g)].map(
    (match) => `hub_${match[1]}`,
  );
  expect(hubCodes).toContain("hub_unreachable");
  for (const code of [
    ...constants,
    ...hubCodes,
    "frame_too_large",
    "too_many_tags",
    "not_registered",
    "unknown_terminal",
  ])
    expect(reasonText(code), code).not.toMatch(/^不明な理由/);
  expect(reasonText("hub_unreachable")).toBe("server から Hub に届きません");
});

// §7.1 の 7 of the terminal connection design: a confirmation is bound to
// the read frame's hub it was opened on.
const HUB = {
  instanceId: "0190a0b0-0000-7000-8000-000000000002",
  hubId: "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f",
  generation: 3,
};

it("a_confirmation_closes_when_the_hub_changes", () => {
  let now: typeof HUB | null = { ...HUB };
  const host = { simulated: false, hub: () => now };
  const seen = confirmationBinding(host);
  expect(seen).toEqual(HUB);
  expect(confirmationStale(host, seen ?? undefined)).toBe(false);
  for (const change of [
    { instanceId: "0190a0b0-0000-7000-8000-0000000000ff" },
    { hubId: "7c2d4e6f-1a3b-4c5d-9e8f-0a1b2c3d4e5f" },
    { generation: 4 },
  ]) {
    now = { ...HUB, ...change };
    expect(
      confirmationStale(host, seen ?? undefined),
      JSON.stringify(change),
    ).toBe(true);
  }
  // Pending again (a frame without values): also closed.
  now = null;
  expect(confirmationStale(host, seen ?? undefined)).toBe(true);
});

it("a confirmation does not open while the hub is pending, and the request carries the one it saw", () => {
  expect(confirmationBinding({ simulated: false, hub: () => null })).toBeNull();
  expect(confirmationBinding({ simulated: false })).toBeNull();
  // A Hub the server cannot tell apart (no hubId) binds nothing either.
  expect(hubBinding({ ...HUB, hubId: null })).toBeNull();
  // The Editor's simulation sends nothing to a Hub: no binding needed.
  expect(confirmationBinding({ simulated: true })).toBeUndefined();
  expect(confirmationStale({ simulated: true }, undefined)).toBe(false);
  const request = buildOperationRequest({
    projectId: "p",
    projectDigest: "d",
    screenId: "s",
    objectId: "o",
    equipmentId: "e",
    slotName: "command",
    choice: { buttonIndex: 0 },
    expectedValue: true,
    hub: HUB,
  });
  expect(request.hub).toEqual(HUB);
  expect(request.hub).not.toBe(HUB);
});
