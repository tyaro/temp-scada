import { expect, it } from "vitest";
import connectionSample from "../../../../../../examples/connection.project.json";
import { connectionAnchorPoint } from "../../connection-geometry";
import { applyCommand } from "../../editor";
import { createProject } from "../../new-project";
import { parseProject, serializeProject, type Project } from "../../project";
import { objectToWorld } from "../../rotation";
import { rectangleFormCommand, rectangleFormValues } from "./rectangle-form";

const added = (project: Project) => project.screens[0].objects.at(-1)!;
function fixture(kind: "rectangle" | "ellipse" | "terminal" | "processBox") {
  const empty = createProject(),
    screenId = empty.screens[0].id;
  return applyCommand(empty, { type: "add", screenId, kind }, "edit");
}
function submit(project: Project, values: Record<string, string>) {
  const selected = added(project);
  const screenId = project.screens[0].id;
  const command = rectangleFormCommand(
    {
      data: { get: (name) => values[name] ?? null },
      objectId: selected.id,
      targetKey: `1:${screenId}:false`,
    },
    { generation: 1, screenId, definition: false, selected },
  );
  return applyCommand(project, command, "edit");
}

it("inserts the terminal and the process box with their form", () => {
  const terminal = fixture("terminal");
  expect(added(terminal)).toMatchObject({
    width: 140,
    height: 56,
    shape: { type: "rectangle", form: { type: "rounded", ratio: 0.5 } },
  });
  const box = fixture("processBox");
  // 縦線は枠線と同じ線で描くので、枠線も入る。
  expect(added(box).shape).toMatchObject({
    type: "rectangle",
    form: { type: "sideLines", inset: 12 },
    paint: { stroke: { width: 2 } },
  });
  for (const project of [terminal, box])
    expect(parseProject(serializeProject(project))).toEqual(project);
});

it("sets, changes and clears the form, and keeps the paint", () => {
  const start = fixture("rectangle");
  expect(rectangleFormValues(added(start))).toEqual({
    rectangleForm: "none",
    cornerRatio: "50",
    sideLineInset: "12",
  });
  const rounded = submit(start, {
    rectangleForm: "rounded",
    cornerRatio: "20",
  });
  expect(added(rounded).shape).toMatchObject({
    form: { type: "rounded", ratio: 0.2 },
  });
  expect(rectangleFormValues(added(rounded)).cornerRatio).toBe("20");
  const lines = submit(rounded, {
    rectangleForm: "sideLines",
    sideLineInset: "8",
  });
  expect(added(lines).shape).toMatchObject({
    form: { type: "sideLines", inset: 8 },
  });
  const cleared = submit(lines, { rectangleForm: "none" });
  expect(added(cleared).shape).toEqual(added(start).shape);
});

it("rejects values outside the saved range and other shapes", () => {
  const project = fixture("rectangle");
  for (const cornerRatio of ["0", "51", "", "a"])
    expect(() =>
      submit(project, { rectangleForm: "rounded", cornerRatio }),
    ).toThrow();
  for (const sideLineInset of ["0", "1001", ""])
    expect(() =>
      submit(project, { rectangleForm: "sideLines", sideLineInset }),
    ).toThrow();
  expect(() => submit(project, {})).toThrow(/形を選択/);
  expect(() => submit(fixture("ellipse"), { rectangleForm: "none" })).toThrow(
    /適用先/,
  );
});

it.each([
  { name: "そのまま", set: {} },
  { name: "縦長", set: { width: 40, height: 80 } },
  { name: "反転", set: { flipX: true } },
  { name: "回転", set: { rotation: 30 } },
  {
    name: "縦長・上下反転・回転",
    set: { height: 120, flipY: true, rotation: 75 },
  },
])("moves the connected line ends onto the new outline ($name)", ({ set }) => {
  const source: any = structuredClone(connectionSample);
  const screenId = source.screens[0].id;
  const [target, , line] = source.screens[0].objects;
  delete target.fill;
  target.shape = structuredClone(added(fixture("rectangle")).shape);
  Object.assign(target, set);
  Object.assign(line.shape.connections.start, { anchor: "right", at: 0.1 });
  line.shape.points[0] = connectionAnchorPoint(target, "right", 0.1);
  let project = parseProject(JSON.stringify(source));
  const lineEnd = () => {
    const object: any = project.screens[0].objects[2];
    return objectToWorld(object, object.shape.points[0]);
  };
  const before = lineEnd();
  const apply = (rectangleForm: any) =>
    applyCommand(
      project,
      {
        type: "update",
        screenId,
        objectId: target.id,
        patch: { rectangleForm },
      },
      "edit",
    );
  project = apply({ type: "rounded", ratio: 0.5 });
  const rounded = lineEnd();
  const expected = connectionAnchorPoint(
    project.screens[0].objects[0] as any,
    "right",
    0.1,
  );
  expect(rounded.x).toBeCloseTo(expected.x, 6);
  expect(rounded.y).toBeCloseTo(expected.y, 6);
  expect(
    Math.hypot(rounded.x - before.x, rounded.y - before.y),
  ).toBeGreaterThan(1);
  // 保存した端点は読込で照合される。
  expect(parseProject(serializeProject(project))).toEqual(project);
  project = apply(null);
  expect(lineEnd().x).toBeCloseTo(before.x, 6);
  expect(lineEnd().y).toBeCloseTo(before.y, 6);
});
