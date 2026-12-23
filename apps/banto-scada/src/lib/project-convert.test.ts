import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { readProjectFile } from "./project-package";
import { currentProject, parseProject } from "./project";

// `scada-model convert`（#609）の出力を Editor の読込で確かめる。Rust 側は tests/convert_cli.rs。
// Node-only fixture IO; keep the application's browser-only type environment.
const { readFileSync } = await vi.importActual<{
  readFileSync(path: URL): Uint8Array<ArrayBuffer>;
}>("node:fs");
const example = (name: string) =>
  readFileSync(new URL(`../../../../examples/${name}`, import.meta.url));
const text = (name: string) => new TextDecoder().decode(example(name));

beforeEach(() =>
  vi.stubGlobal(
    "createImageBitmap",
    vi.fn(async () => ({ width: 2, height: 1, close() {} })),
  ),
);
afterEach(() => vi.unstubAllGlobals());

it("converts the legacy sample to the same Project as the CLI", async () => {
  const converted = await readProjectFile(
    new Blob([example("legacy-converted.project.json")]),
  );
  expect(converted.project).toEqual(
    currentProject(parseProject(text("legacy.project.json"))),
  );
  expect(converted.project.manifest.schemaVersion).toBe("0.38.0");
});

it("opens the package that the CLI wrote, with its images", async () => {
  const open = (name: string) => readProjectFile(new Blob([example(name)]));
  const old = await open("symbol-image.bantoscada");
  const converted = await open("symbol-image-converted.bantoscada");
  try {
    expect(converted.project).toEqual(currentProject(old.project));
    expect(converted.project.assets.length).toBeGreaterThan(0);
    for (const { sha256 } of converted.project.assets)
      expect(await converted.store.blob(sha256).arrayBuffer()).toEqual(
        await old.store.blob(sha256).arrayBuffer(),
      );
  } finally {
    old.store.dispose();
    converted.store.dispose();
  }
});

it("names the version of a Project that cannot be opened", () => {
  const project = JSON.parse(text("minimal.project.json"));
  for (const version of ["0.36.0", "0.39.0"]) {
    project.manifest.schemaVersion = version;
    expect(() => parseProject(JSON.stringify(project))).toThrow(
      `Project の版 ${version} は開けません`,
    );
  }
});
