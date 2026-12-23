import { expect, it } from "vitest";
import { PRINT_AREA, printPlacement } from "./print-sheet";

const mm = (px: number) => (px * 25.4) / 96;

it.each([
  { width: 1600, height: 400 },
  { width: 480, height: 1200 },
  { width: 300, height: 100 },
])("fits $width x $height into the page and centers it", (frame) => {
  const { scale, left } = printPlacement(frame);
  const width = mm(frame.width * scale),
    height = mm(frame.height * scale);
  expect(width).toBeLessThanOrEqual(PRINT_AREA.width + 1e-6);
  expect(height).toBeLessThanOrEqual(PRINT_AREA.height + 1e-6);
  expect(
    Math.min(PRINT_AREA.width - width, PRINT_AREA.height - height),
  ).toBeCloseTo(0);
  expect(left).toBeCloseTo((PRINT_AREA.width - width) / 2);
});
