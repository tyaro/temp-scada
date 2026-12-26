import { remapConnections } from "./connections";
import { completeGroupSelection, groupsOf } from "./geometric-groups";
import { clipboardDependencies } from "./clipboard-dependencies";
import { referencedAlarmIds } from "./alarm-references";
import { referencedAlarmTableIds } from "./event-list";
import { referencedTrendIds } from "./trend-references";
import {
  parseProject,
  serializeProject,
  type Project,
  type ScreenObject,
  type Shape,
} from "./project";
import { templateReferenceProject } from "./screen-template";
import { detachTextArgument, textArgumentOf } from "./symbol-text";
export const CLIPBOARD_LIMIT = 4 * 1024 * 1024;
export const IMAGE_CLIPBOARD_LIMIT = 32 * 1024 * 1024;
export const CLIPBOARD_IMAGE_BYTES = 16 * 1024 * 1024;
export interface ClipboardImage {
  sha256: string;
  data: string;
}
export interface ObjectClipboard {
  format: "banto-scada.objects";
  version: 1 | 2 | 3 | 4;
  images?: ClipboardImage[];
  origin: string;
  project: Project;
  /**
   * 画面切替ボタンの行き先のうち、clipboard の画面に含まれないもの（配置ID→画面ID）。
   * fragment の中では行き先を外して検査を通し、貼付け先に同じ画面があるときだけ戻す。
   * 仕様: docs/design/graphics/nav-button.md
   */
  navTargets?: Record<string, string>;
  /** 画面の一覧（配置ID→並べる画面ID）。fragment の中では空にし、貼付け先にある画面だけ戻す。 */
  pageLists?: Record<string, string[]>;
}
export function parseClipboard(text: string): ObjectClipboard {
  if (
    text.length > IMAGE_CLIPBOARD_LIMIT ||
    new TextEncoder().encode(text).length > IMAGE_CLIPBOARD_LIMIT
  )
    throw new Error("画像clipboardのデータが32MiBを超えています");
  const value: unknown = JSON.parse(text);
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Error("SCADAの図形コピーではありません");
  const data = value as Record<string, unknown>;
  const assetEnvelope =
    data.version === 2 || data.version === 3 || data.version === 4;
  if (
    Object.keys(data)
      .filter((key) => key !== "navTargets" && key !== "pageLists")
      .sort()
      .join(",") !==
      (assetEnvelope
        ? "format,images,origin,project,version"
        : "format,origin,project,version") ||
    data.format !== "banto-scada.objects" ||
    (data.version !== 1 &&
      data.version !== 2 &&
      data.version !== 3 &&
      data.version !== 4) ||
    typeof data.origin !== "string" ||
    !data.origin.length ||
    data.origin.length > 100
  )
    throw new Error("SCADAの図形コピーの形式またはバージョンが不正です");
  if (
    data.version === 1 &&
    (text.length > CLIPBOARD_LIMIT ||
      new TextEncoder().encode(text).length > CLIPBOARD_LIMIT)
  )
    throw new Error("クリップボードのデータが4MiBを超えています");
  if (
    assetEnvelope &&
    new TextEncoder().encode(JSON.stringify(data.project)).length >
      CLIPBOARD_LIMIT
  )
    throw new Error("clipboardの図形・宣言は4MiB以下にしてください。");
  const project = parseProject(JSON.stringify(data.project));
  const navTargets = parseNavTargets(project, data.navTargets);
  const pageLists = parsePageLists(project, data.pageLists);
  // トレンドの定義は配置が指すものだけを、照合のために添える（貼付け先へは取り込まない）。
  if (
    (project.trends?.length ?? 0) !==
    referencedTrendIds(project.screens.flatMap((s) => s.objects)).size
  )
    throw new Error("clipboardのトレンドの定義の形式が不正です");
  // 警報の定義は小札・数値の文字（alarmColor）が指すものだけを、表は警報の一覧が指すもの
  // だけを、照合のために添える。
  if (project.alarms) {
    const objects = project.screens.flatMap((s) => s.objects);
    const badgeAlarmIds = referencedAlarmIds(objects);
    const tableIds = referencedAlarmTableIds(objects);
    const { definitions: _definitions, tables = [], ...rest } = project.alarms;
    if (
      Object.keys(rest).length ||
      tables.length !== tableIds.size ||
      tables.some(({ classes }) => classes.length) ||
      project.alarms.definitions.length !== badgeAlarmIds.size ||
      project.alarms.definitions.some((d) => !badgeAlarmIds.has(d.id))
    )
      throw new Error("clipboardの警報の定義の形式が不正です");
  }
  if (
    project.equipment?.length ||
    project.equipmentTypes?.length ||
    project.screens.some((screen) =>
      screen.objects.some(
        (object) =>
          (object.shape.type === "symbol" && object.shape.equipmentId) ||
          tableCellsUseEquipment(object.shape),
      ),
    )
  )
    throw new Error(
      "機器の関連付けを含むclipboardには対応していません。Project全体の保存を使ってください。",
    );
  if (data.version === 1 && project.assets.length)
    throw new Error(
      "画像を含むコピーの貼り付けは未対応です。画像同梱Projectを使ってください。",
    );
  if (
    (data.version === 4
      ? project.screens.length < 2
      : project.screens.length !== 1) ||
    !project.screens[0].objects.length
  )
    throw new Error("コピー対象の図形がありません");
  if (
    data.version !== 3 &&
    data.version !== 4 &&
    project.screens[0].groups.length
  )
    throw new Error("グループはclipboard v3で指定してください");
  if (data.version === 3 && !project.screens[0].groups.length)
    throw new Error("clipboard v3にはグループが必要です");
  if (assetEnvelope) {
    if (
      (data.version === 2 && !project.assets.length) ||
      project.screens[0].backgroundImage ||
      project.screens[0].folders.length
    )
      throw new Error(
        "画像clipboardには選択した配置と必要な資産だけを含めてください。",
      );
    const dependencies = clipboardDependencies(
      project,
      project.screens[0].objects,
    );
    const usedSymbols = dependencies.symbols;
    if (
      data.version === 4 &&
      (!dependencies.screens.size ||
        dependencies.screens.size !== project.screens.length - 1 ||
        project.screens
          .slice(1)
          .some((screen) => !dependencies.screens.has(screen.id)) ||
        dependencies.assets.size !== project.assets.length ||
        project.assets.some((asset) => !dependencies.assets.has(asset.id)))
    )
      throw new Error(
        "埋込画面clipboardには必要な画面・資産だけを含めてください。",
      );
    if (
      project.symbols.length !== usedSymbols.size ||
      project.symbols.some((symbol) => !usedSymbols.has(symbol.id))
    )
      throw new Error("画像clipboardに未使用のSymbol定義があります。");
    const images = data.images;
    if (!Array.isArray(images) || images.length !== project.assets.length)
      throw new Error("画像clipboardの原本が不足しているか余分です。");
    let size = 0;
    const seen = new Set<string>();
    for (const image of images) {
      if (
        !image ||
        typeof image !== "object" ||
        Array.isArray(image) ||
        Object.keys(image).sort().join(",") !== "data,sha256" ||
        typeof image.data !== "string"
      )
        throw new Error("画像clipboardの原本形式が不正です。");
      const asset = project.assets.find((a) => a.sha256 === image.sha256);
      if (!asset || seen.has(image.sha256))
        throw new Error("画像clipboardの原本hashが重複または不一致です。");
      seen.add(image.sha256);
      size += asset.byteLength;
      if (size > CLIPBOARD_IMAGE_BYTES)
        throw new Error("clipboardの画像原本は合計16MiB以下にしてください。");
      if (
        image.data.length !== 4 * Math.ceil(asset.byteLength / 3) ||
        !/^[A-Za-z0-9+/]*={0,2}$/.test(image.data)
      )
        throw new Error(
          "画像clipboardのbase64形式または宣言サイズが不正です。",
        );
    }
  }
  return {
    format: "banto-scada.objects",
    version: data.version,
    origin: data.origin,
    project,
    ...(assetEnvelope ? { images: data.images as ClipboardImage[] } : {}),
    ...(navTargets ? { navTargets } : {}),
    ...(pageLists ? { pageLists } : {}),
  };
}
/** 空にした画面の一覧だけを指す、配置ID→並べる画面IDの表。 */
function parsePageLists(project: Project, value: unknown) {
  if (value === undefined) return undefined;
  const emptied = new Set(
    project.screens.flatMap((screen) =>
      screen.objects.flatMap(({ id, shape }) =>
        shape.type === "pageList" && !shape.screenIds.length ? [id] : [],
      ),
    ),
  );
  const entries =
    value && typeof value === "object" && !Array.isArray(value)
      ? Object.entries(value)
      : [];
  if (
    !entries.length ||
    entries.some(
      ([id, screenIds]) =>
        !emptied.has(id) ||
        !Array.isArray(screenIds) ||
        !screenIds.length ||
        screenIds.length > 100 ||
        screenIds.some(
          (screenId) =>
            typeof screenId !== "string" ||
            !screenId.length ||
            screenId.length > 100,
        ),
    )
  )
    throw new Error("画面の一覧の形式が不正です");
  return Object.fromEntries(entries) as Record<string, string[]>;
}
/**
 * 行き先を外した画面切替ボタンだけを指す、配置ID→画面IDの表。ひな形の次・前のページは
 * 画面IDの代わりに `nextPage`・`previousPage` を入れる。
 */
function parseNavTargets(project: Project, value: unknown) {
  if (value === undefined) return undefined;
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Error("画面切替ボタンの行き先の形式が不正です");
  const untargeted = new Set(
    project.screens.flatMap((screen) =>
      screen.objects.flatMap((object) =>
        object.shape.type === "navButton" && !object.shape.target
          ? [object.id]
          : [],
      ),
    ),
  );
  const entries = Object.entries(value);
  if (
    !entries.length ||
    entries.some(
      ([id, screenId]) =>
        !untargeted.has(id) ||
        typeof screenId !== "string" ||
        !screenId.length ||
        screenId.length > 100,
    )
  )
    throw new Error("画面切替ボタンの行き先の形式が不正です");
  return Object.fromEntries(entries) as Record<string, string>;
}
export function copyObjectSnapshot(
  saved: Project,
  targetId: string,
  ids: string[],
  origin: string,
): Omit<ObjectClipboard, "version" | "images"> {
  // 埋め込む相手がひな形の行のページのこともある（#536）。
  const project = templateReferenceProject(saved);
  // 配置は保存した形から写す（検査用の形は、次・前のページの行き先を外している）。
  const target = [
    ...saved.screens,
    ...project.screens,
    ...project.symbols,
  ].find((s) => s.id === targetId);
  const wanted = new Set(ids);
  if (!target || !wanted.size || wanted.size !== ids.length)
    throw new Error("コピーする配置を選択してください");
  completeGroupSelection(target, ids);
  const objects: ScreenObject[] = target.objects
    .filter((o) => wanted.has(o.id))
    .map((object) => ({ ...object }));
  if (objects.length !== wanted.size)
    throw new Error("コピー対象が見つかりません");
  const copyIds = new Map(objects.map((object) => [object.id, object.id]));
  for (const object of objects) remapConnections(object, copyIds);
  const dependencies = clipboardDependencies(project, objects);
  const dependencyScreens = project.screens.filter((screen) =>
    dependencies.screens.has(screen.id),
  );
  const trendIds = referencedTrendIds([
    ...objects,
    ...dependencyScreens.flatMap((s) => s.objects),
  ]);
  // 小札・数値の文字（alarmColor）が指す警報の定義だけを clipboard に添える
  // （貼付け先へは取り込まない。同じ定義は 1 件）。
  const badgeAlarmIds = referencedAlarmIds([
    ...objects,
    ...dependencyScreens.flatMap((s) => s.objects),
  ]);
  const tableIds = referencedAlarmTableIds([
    ...objects,
    ...dependencyScreens.flatMap((s) => s.objects),
  ]);
  if (
    [...objects, ...dependencyScreens.flatMap((screen) => screen.objects)].some(
      (object) =>
        (object.shape.type === "symbol" && object.shape.equipmentId) ||
        tableCellsUseEquipment(object.shape),
    )
  )
    throw new Error(
      "機器の関連付けを含むコピー・切り取りは未対応です。同じ機器の表示は配置の複製または画面の複製を使ってください。",
    );
  if (
    objects.some(
      (object) =>
        (object.shape.type === "level" && object.shape.slotBinding) ||
        object.shape.type === "switch" ||
        (object.shape.type === "table" &&
          object.shape.cells.some((row) =>
            row.some((cell) => cell.slotBinding),
          )) ||
        (object.shape.type === "text" &&
          (object.shape.slotBinding || object.shape.equipmentProperty)),
    )
  )
    throw new Error(
      "slot表示単体・機器情報単体のコピー・切り取りは未対応です。共有Symbol全体のコピーまたは定義内の複製を使ってください。",
    );
  // 文字だけのコピーは宣言を持てないので、宣言を外して既定の文言の固定の文字にする（#345）。
  for (const object of objects)
    if (textArgumentOf(object.shape) !== undefined) {
      object.shape = structuredClone(object.shape);
      detachTextArgument(object);
    }
  // A screen follower copies with its source (paste remaps the reference);
  // a follower alone, or any follower in a definition, would point outside.
  if (
    objects.some(
      (object) =>
        "stateColor" in object.shape &&
        object.shape.stateColor &&
        !(
          "background" in target && copyIds.has(object.shape.stateColor.textId)
        ),
    )
  )
    throw new Error(
      "状態色に追従する図形は、配色元のTextと一緒に選択しないとコピー・切り取りできません。共有Symbol全体のコピーまたは定義内の複製を使ってください。",
    );
  // Clipboard placements deliberately start at the destination root.
  for (const object of objects) delete object.folderId;
  // 画面切替ボタンの行き先が clipboard の画面に無いときは外し、別表に控える。
  const fragmentScreens = new Set([
    target.id,
    ...dependencyScreens.map((screen) => screen.id),
  ]);
  const navTargets: Record<string, string> = {};
  const pageLists: Record<string, string[]> = {};
  const detachNavTarget = (object: ScreenObject): ScreenObject => {
    if (object.shape.type === "pageList" && object.shape.screenIds.length) {
      pageLists[object.id] = object.shape.screenIds;
      return {
        ...object,
        shape: { ...object.shape, screenIds: [] },
      } as ScreenObject;
    }
    if (object.shape.type !== "navButton") return object;
    const { target } = object.shape;
    if (target?.kind === "nextPage" || target?.kind === "previousPage")
      navTargets[object.id] = target.kind;
    else if (target?.kind === "screen" && !fragmentScreens.has(target.screenId))
      navTargets[object.id] = target.screenId;
    else return object;
    const shape = { ...object.shape };
    delete shape.target;
    return { ...object, shape } as ScreenObject;
  };
  objects.splice(0, objects.length, ...objects.map(detachNavTarget));
  const fragmentDependencies = dependencyScreens.map((screen) => ({
    ...screen,
    objects: screen.objects.map(detachNavTarget),
  }));
  const fragment: Project = {
    ...(project.localization ? { localization: project.localization } : {}),
    manifest: { ...project.manifest },
    assets: project.assets.filter((asset) => dependencies.assets.has(asset.id)),
    screens: [
      {
        id: target.id,
        name: target.name,
        width: target.width,
        height: target.height,
        background:
          "background" in target && typeof target.background === "string"
            ? target.background
            : "#0b1220",
        objects,
        folders: [],
        groups: groupsOf(target)
          .filter((group) => group.memberIds.every((id) => wanted.has(id)))
          .map((group) => ({
            id: group.id,
            ...(group.name === undefined ? {} : { name: group.name }),
            memberIds: [...group.memberIds],
          })),
      },
      ...fragmentDependencies,
    ],
    symbols: project.symbols.filter((s) => dependencies.symbols.has(s.id)),
    ...(trendIds.size
      ? { trends: (project.trends ?? []).filter(({ id }) => trendIds.has(id)) }
      : {}),
    ...(badgeAlarmIds.size || tableIds.size
      ? {
          alarms: {
            // 種別と区分の項目は添えないので、その値も外す（照合には使わない）。
            definitions: (project.alarms?.definitions ?? [])
              .filter((definition) => badgeAlarmIds.has(definition.id))
              .map(({ labels: _labels, ...definition }) => definition),
            ...(tableIds.size
              ? {
                  tables: (project.alarms?.tables ?? [])
                    .filter(({ id }) => tableIds.has(id))
                    .map(({ id, name, view }) => ({
                      id,
                      name,
                      classes: [],
                      view,
                    })),
                }
              : {}),
          },
        }
      : {}),
  };
  return {
    format: "banto-scada.objects",
    origin,
    project: parseProject(serializeProject(fragment)),
    ...(Object.keys(navTargets).length ? { navTargets } : {}),
    ...(Object.keys(pageLists).length ? { pageLists } : {}),
  };
}
export function copyObjects(
  project: Project,
  targetId: string,
  ids: string[],
  origin: string,
): string {
  const snapshot = copyObjectSnapshot(project, targetId, ids, origin);
  return serializeObjectClipboard(snapshot);
}
export function serializeObjectClipboard(
  snapshot: Omit<ObjectClipboard, "version" | "images">,
): string {
  if (snapshot.project.assets.length)
    throw new Error("画像を含むコピーは原本付きclipboardを使ってください。");
  const text = JSON.stringify(
    snapshot.project.screens.length > 1
      ? { ...snapshot, version: 4, images: [] }
      : snapshot.project.screens[0].groups.length
        ? { ...snapshot, version: 3, images: [] }
        : { ...snapshot, version: 1 },
  );
  parseClipboard(text);
  return text;
}

/** 画面直下の表のセルが機器の slot を指す（#312 W3a。機器の関連付けと同じく写さない）。 */
function tableCellsUseEquipment(shape: Shape): boolean {
  return (
    shape.type === "table" &&
    shape.cells.some((row) => row.some((cell) => cell.equipmentSlot))
  );
}
