import { test, expect } from "@playwright/test";
import sample from "../examples/shape-label.project.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 矩形の形（#344）: 角の丸い端子と、両脇に縦線のある工程の箱。
for (const theme of ["light", "dark"])
  test(`角丸と両脇の縦線を描き、文字を内側に収める（${theme}）`, async ({
    page,
  }) => {
    const project: any = structuredClone(sample);
    const screen = project.screens[0];
    const base = screen.objects.find((o: any) => o.name === "矩形の文字");
    const make = (index: number, form: unknown, stroke = true) => {
      const object = structuredClone(base);
      object.id = `0199ff44-0000-7000-8000-00000000000${index}`;
      object.name = `箱${index}`;
      object.order = index;
      Object.assign(object, { x: 40, y: 20 + index * 120 });
      Object.assign(object, { width: 200, height: 80, rotation: 0 });
      delete object.flipX;
      delete object.flipY;
      object.shape.form = form;
      object.shape.paint.stroke = stroke
        ? { color: "#112233", width: 3 }
        : null;
      return object;
    };
    screen.groups = [];
    screen.folders = [];
    screen.objects = [
      make(0, { type: "rounded", ratio: 0.5 }),
      make(1, { type: "sideLines", inset: 16 }),
      make(2, { type: "sideLines", inset: 16 }, false),
    ];
    await page.goto("/");
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "rectangle-form.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
    await chooseTheme(page, theme);
    const box = (index: number) =>
      mainCanvas(page).locator(
        `[data-object-id="${screen.objects[index].id}"]`,
      );
    const text = (index: number) =>
      box(index).locator("[data-shape-label] svg[data-text-layout]");
    await expect(box(0).locator('rect[rx="40"]')).toHaveCount(1);
    await expect(box(0).locator("[data-side-lines]")).toHaveCount(0);
    const lines = box(1).locator("[data-side-lines]");
    await expect(lines).toHaveAttribute("d", "M16 0V80M184 0V80");
    await expect(lines).toHaveAttribute("stroke", "#112233");
    await expect(lines).toHaveAttribute("stroke-width", "3");
    await expect(text(1)).toHaveAttribute("width", "165");
    // 枠線の無い箱は、縦線も引かない。
    await expect(box(2).locator("[data-side-lines]")).toHaveCount(0);
  });
