import { afterEach, beforeEach, expect, it, vi } from "vitest";
import symbolImage from "../../../../examples/symbol-image.project.json";
import alarmCases from "../../../../examples/alarm-definition-cases.json";
import recordingExample from "../../../../examples/recording.project.json";
import { parseRecordingPlan } from "./recording-plan";
import { zipSync, unzipSync } from "fflate";
import { AssetStore, sha256 } from "./image-assets";
import { createProject } from "./new-project";
import { applyCommand, newId } from "./editor";
import { readProjectFile, writeProjectPackage } from "./project-package";
import { currentProject, parseProject } from "./project";
const png = Uint8Array.from(
  atob(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jVhEAAAAASUVORK5CYII=",
  ),
  (c) => c.charCodeAt(0),
);
beforeEach(() =>
  vi.stubGlobal(
    "createImageBitmap",
    vi.fn(async () => ({ width: 1, height: 1, close() {} })),
  ),
);
afterEach(() => vi.unstubAllGlobals());
it("keeps the portable Symbol image example aligned with its current Project and original PNG", async () => {
  // Node-only fixture IO; keep the application's browser-only type environment.
  const { readFileSync } = await vi.importActual<{
    readFileSync(path: URL): Uint8Array;
  }>("node:fs");
  vi.stubGlobal(
    "createImageBitmap",
    vi.fn(async () => ({ width: 2, height: 1, close() {} })),
  );
  const bytes = readFileSync(
    new URL("../../../../examples/symbol-image.bantoscada", import.meta.url),
  );
  const original = readFileSync(
    new URL("../../../../examples/assets/symbol-image.png", import.meta.url),
  );
  const result = await readProjectFile(new Blob([new Uint8Array(bytes)]));
  try {
    expect(result.project).toEqual(symbolImage);
    const updated = currentProject(result.project);
    updated.localization = { defaultLocale: "ja", locales: ["ja", "en"] };
    updated.screens = updated.screens.map((screen) => ({
      ...screen,
      nameTranslations: { en: "Plant" },
    }));
    const copy = await readProjectFile(
      await writeProjectPackage(updated, result.store),
    );
    try {
      expect(copy.project).toEqual(updated);
      expect(
        await copy.store.blob(symbolImage.assets[0].sha256).arrayBuffer(),
      ).toEqual(
        await result.store.blob(symbolImage.assets[0].sha256).arrayBuffer(),
      );
      expect(result.project.manifest.schemaVersion).toBe("0.37.0");
    } finally {
      copy.store.dispose();
    }
    expect(
      new Uint8Array(
        await result.store.blob(symbolImage.assets[0].sha256).arrayBuffer(),
      ),
    ).toEqual(new Uint8Array(original));
  } finally {
    result.store.dispose();
  }
});
it("keeps the Rust alarm package fixture aligned with the TypeScript writer", async () => {
  const { readFileSync } = await vi.importActual<{
    readFileSync(path: URL): Uint8Array;
  }>("node:fs");
  vi.stubGlobal(
    "createImageBitmap",
    vi.fn(async () => ({ width: 2, height: 1, close() {} })),
  );
  const sample = readFileSync(
    new URL("../../../../examples/symbol-image.bantoscada", import.meta.url),
  );
  const expected = readFileSync(
    new URL("../../../../examples/alarm-writer.bantoscada", import.meta.url),
  );
  const opened = await readProjectFile(new Blob([new Uint8Array(sample)]));
  try {
    const project = parseProject(
      JSON.stringify({ ...symbolImage, alarms: alarmCases[0].alarms }),
    );
    const generated = unzipSync(
      new Uint8Array(
        await (await writeProjectPackage(project, opened.store)).arrayBuffer(),
      ),
    );
    const fixtureFiles = unzipSync(new Uint8Array(expected));
    expect(Object.keys(generated).sort()).toEqual(
      Object.keys(fixtureFiles).sort(),
    );
    for (const [name, bytes] of Object.entries(generated))
      expect(bytes).toEqual(fixtureFiles[name]);
  } finally {
    opened.store.dispose();
  }
});
async function fixture() {
  const project = createProject(),
    store = new AssetStore(),
    metadata = await store.put(new Blob([png]), "原本.png"),
    asset = { ...metadata, id: newId() };
  return {
    project: applyCommand(
      project,
      {
        type: "set-background-image",
        screenId: project.screens[0].id,
        asset,
        image: { assetId: asset.id, fit: "contain", opacity: 0.5 },
      },
      "edit",
    ),
    store,
  };
}
async function alter(
  change: (files: Record<string, Uint8Array>) => void,
  checksum = false,
) {
  const { project, store } = await fixture(),
    files = unzipSync(
      new Uint8Array(
        await (await writeProjectPackage(project, store)).arrayBuffer(),
      ),
    );
  change(files);
  if (checksum) {
    const sums: Record<string, string> = {};
    for (const [name, data] of Object.entries(files))
      if (name !== "checksums.json")
        sums[name] = await sha256(new Blob([data as Uint8Array<ArrayBuffer>]));
    files["checksums.json"] = new TextEncoder().encode(JSON.stringify(sums));
  }
  return new Blob([zipSync(files, { level: 0 }) as Uint8Array<ArrayBuffer>]);
}
it("round trips original assets with a fresh Store and still opens asset-free JSON", async () => {
  const { project, store } = await fixture();
  project.recordingPlan = parseRecordingPlan(recordingExample.recordingPlan);
  const archive = await writeProjectPackage(project, store),
    result = await readProjectFile(archive);
  expect(result.project).toEqual(project);
  expect(result.store).not.toBe(store);
  expect(
    new Uint8Array(
      await result.store.blob(project.assets[0].sha256).arrayBuffer(),
    ),
  ).toEqual(png);
  const plain = createProject();
  expect(
    (await readProjectFile(new Blob([JSON.stringify(plain)]))).project,
  ).toEqual(plain);
  await expect(
    readProjectFile(new Blob([JSON.stringify(project)])),
  ).rejects.toThrow(/JSON単体/);
  result.store.dispose();
  store.dispose();
});
it("rejects corrupt checksums, unsupported profiles and missing/extra files before adoption", async () => {
  await expect(
    readProjectFile(
      await alter((files) => {
        files["project.json"][5] ^= 1;
      }),
    ),
  ).rejects.toThrow(/checksum/);
  await expect(
    readProjectFile(
      await alter((files) => {
        const data = JSON.parse(
          new TextDecoder().decode(files["manifest.json"]),
        );
        data.profile = "other";
        files["manifest.json"] = new TextEncoder().encode(JSON.stringify(data));
      }, true),
    ),
  ).rejects.toThrow(/profile/);
  // `scada-model` の読取（package.rs）も同じものを断る。
  const edit = (name: string, change: (data: any) => void) =>
    alter((files) => {
      const data = JSON.parse(new TextDecoder().decode(files[name]));
      change(data);
      files[name] = new TextEncoder().encode(JSON.stringify(data));
    }, true);
  await expect(
    readProjectFile(
      await edit("manifest.json", (data) => (data.note = "dropped")),
    ),
  ).rejects.toThrow(/profile/);
  for (const manifest of [{ projectId: "other" }, null])
    await expect(
      readProjectFile(
        await edit("project.json", (data) => (data.manifest = manifest)),
      ),
    ).rejects.toThrow(/Project内容が不正/);
  await expect(
    readProjectFile(
      await alter((files) => {
        delete files[
          Object.keys(files).find((name) => name.startsWith("assets/"))!
        ];
      }, true),
    ),
  ).rejects.toThrow(/不足/);
  await expect(
    readProjectFile(
      await alter((files) => {
        files["unknown.txt"] = new Uint8Array([1]);
      }, true),
    ),
  ).rejects.toThrow(/未対応/);
  await expect(
    readProjectFile(
      await alter((files) => {
        files["../project.json"] = new Uint8Array([1]);
      }, true),
    ),
  ).rejects.toThrow(/未対応/);
});
it("checks declared bytes after checksums, and rejects truncation, encryption and duplicate local entries", async () => {
  await expect(
    readProjectFile(
      await alter((files) => {
        const content = JSON.parse(
          new TextDecoder().decode(files["project.json"]),
        );
        content.assets[0].width = 2;
        files["project.json"] = new TextEncoder().encode(
          JSON.stringify(content),
        );
      }, true),
    ),
  ).rejects.toThrow(/宣言/);
  const { project, store } = await fixture(),
    bytes = new Uint8Array(
      await (await writeProjectPackage(project, store)).arrayBuffer(),
    );
  await expect(readProjectFile(new Blob([bytes.slice(0, -1)]))).rejects.toThrow(
    /終端/,
  );
  const encrypted = bytes.slice(),
    view = new DataView(encrypted.buffer);
  for (let i = 0; i < encrypted.length - 46; i++)
    if (view.getUint32(i, true) === 0x02014b50) {
      view.setUint16(i + 8, 1, true);
      break;
    }
  await expect(readProjectFile(new Blob([encrypted]))).rejects.toThrow(
    /未対応/,
  );
  const duplicate = bytes.slice(),
    dv = new DataView(duplicate.buffer),
    end = duplicate.length - 22,
    first = dv.getUint32(end + 16, true),
    second =
      first +
      46 +
      dv.getUint16(first + 28, true) +
      dv.getUint16(first + 30, true) +
      dv.getUint16(first + 32, true);
  dv.setUint32(second + 42, dv.getUint32(first + 42, true), true);
  await expect(readProjectFile(new Blob([duplicate]))).rejects.toThrow(/重複/);
  const undersized = bytes.slice(),
    uv = new DataView(undersized.buffer);
  uv.setUint32(first + 24, 1, true);
  await expect(readProjectFile(new Blob([undersized]))).rejects.toThrow(
    /実展開量/,
  );
});

it("reads a standard deflated package through the bounded streaming decoder", async () => {
  const { project, store } = await fixture(),
    archive = await writeProjectPackage(project, store),
    files = unzipSync(new Uint8Array(await archive.arrayBuffer())),
    compressed = zipSync(files, { level: 6 });
  const result = await readProjectFile(
    new Blob([compressed as Uint8Array<ArrayBuffer>]),
  );
  expect(result.project).toEqual(project);
  result.store.dispose();
  store.dispose();
});
