import type { ProjectTranslations } from "../project";
import {
  projectTranslation,
  displayRows,
  setScreenTranslation,
} from "../screen-localization";
import { frameScreenIds } from "../operator-frame";
import { hasPage } from "../screen-template";
import { remapConnections } from "../connections";
import {
  getBounds,
  isAreaShape,
  type Project,
  type Screen,
  type SymbolDefinition,
  type ScreenObject,
} from "../project";
import { parseClipboard } from "../clipboard";
import { assertAlarmBadgePasteTarget } from "../alarm-badge";
import { assertEventListPasteTarget } from "../event-list";
import { assertAlarmColorPasteTarget } from "../alarm-references";
import { assertTrendPasteTarget } from "../trend-references";
import { canList } from "../page-list";
import { shapeTagBindings } from "../shape-bindings";
import type { PasteCommand } from "./commands";
import { deleteTextValue } from "./text-argument-handler";
import {
  newId,
  registerAsset,
  remapStateColor,
  renewOwnerIds,
} from "./model-helpers";

/** 貼り付けると捨てる、配置ごとの文言の数。同じ Project の今の定義に宣言が無いもの。 */
export function droppedPasteTexts(
  project: Project,
  text: string,
  origin: string,
): number {
  const fragment = parseClipboard(text);
  if (
    fragment.origin !== origin ||
    fragment.project.manifest.projectId !== project.manifest.projectId
  )
    return 0;
  const [target, ...sources] = fragment.project.screens;
  return [target, ...sources.filter(({ id }) => !hasPage(project.screens, id))]
    .flatMap(({ objects }) => objects)
    .reduce((count, { shape }) => {
      if (shape.type !== "symbol" || !shape.textValues) return count;
      const live = project.symbols.find(({ id }) => id === shape.symbolId);
      return live
        ? count +
            Object.keys(shape.textValues).filter(
              (key) => !live.textArguments?.some(({ id }) => id === key),
            ).length
        : count;
    }, 0);
}

export function applyPasteCommand(
  next: Project,
  screen: Screen | SymbolDefinition,
  command: PasteCommand,
  originalProjectId: string,
  definitionId?: string,
): void {
  const fragment = parseClipboard(command.text);
  const objects = fragment.project.screens[0].objects;
  const groups = fragment.project.screens[0].groups;
  if (definitionId && groups.length)
    throw new Error("Symbol定義内へのグループ貼り付けには対応していません");
  if (
    definitionId &&
    objects.some(
      (o) =>
        o.shape.type === "symbol" ||
        o.shape.type === "screenView" ||
        o.shape.type === "navButton" ||
        o.shape.type === "pageList" ||
        o.shape.type === "alarmBadge" ||
        o.shape.type === "alarmBanner" ||
        o.shape.type === "eventList" ||
        o.shape.type === "trend" ||
        shapeTagBindings(o.shape).length > 0,
    )
  )
    throw new Error(
      "Symbol定義には埋込画面・画面切替ボタン・画面の一覧・警報の小札・警報の帯・警報の一覧・トレンド・Symbol配置・タグ付きのText・液位・表を貼り付けできません",
    );
  if (
    !Number.isFinite(command.center.x) ||
    !Number.isFinite(command.center.y) ||
    !Number.isFinite(command.offset ?? 0)
  )
    throw new Error("貼り付け先は有限の座標にしてください");
  // clipboard の外に控えた行き先を戻す。貼付け先に無い画面は remapReferences で外す。
  for (const source of fragment.project.screens)
    for (const object of source.objects) {
      if (object.shape.type === "pageList")
        object.shape.screenIds = [...(fragment.pageLists?.[object.id] ?? [])];
      const target = fragment.navTargets?.[object.id];
      if (!target || object.shape.type !== "navButton") continue;
      if (target === "nextPage" || target === "previousPage") {
        // 次・前のページは、ひな形の画面でだけ意味を持つ。
        if ("template" in screen && screen.template)
          object.shape.target = { kind: target };
      } else object.shape.target = { kind: "screen", screenId: target };
    }
  const sameWorkspace =
    fragment.origin === command.origin &&
    fragment.project.manifest.projectId === originalProjectId;
  const screenReferences = new Map<string, string>();
  const importedScreens: Screen[] = [];
  for (const source of fragment.project.screens.slice(1)) {
    const live = sameWorkspace ? hasPage(next.screens, source.id) : false;
    if (live) screenReferences.set(source.id, source.id);
    else {
      const copy = renewOwnerIds(JSON.parse(JSON.stringify(source)) as Screen);
      const sourceLocale = fragment.project.localization?.defaultLocale ?? "ja";
      const targetLocale = next.localization?.defaultLocale ?? "ja";
      if (sourceLocale !== targetLocale) {
        copy.name = source.nameTranslations?.[targetLocale] ?? source.name;
        setScreenTranslation(next, copy, source.name);
      } else {
        const other = sourceLocale === "ja" ? "en" : "ja";
        const translation = source.nameTranslations?.[other];
        if (translation) setScreenTranslation(next, copy, translation);
      }
      importedScreens.push(copy);
      screenReferences.set(source.id, copy.id);
    }
  }
  // Stop snapshot dependency expansion at reused live screens.
  const importedObjects = [
    ...objects,
    ...importedScreens.flatMap((source) => source.objects),
  ];
  // トレンドの定義も取り込まない。貼付け先の同じ id の、今の定義を指す。
  for (const object of importedObjects)
    if (object.shape.type === "trend")
      assertTrendPasteTarget(
        object.shape.trendId,
        fragment.project.trends ?? [],
        next.trends ?? [],
      );
  // 警報の定義は取り込まない。小札は貼付け先の同じ id の定義と限界を、数値の文字
  // （alarmColor）は同じ id の定義を指す。
  for (const object of importedObjects)
    assertEventListPasteTarget(
      object.shape,
      fragment.project.alarms?.tables ?? [],
      next.alarms?.tables ?? [],
    );
  for (const object of importedObjects)
    if (object.shape.type === "alarmBadge")
      assertAlarmBadgePasteTarget(
        object.shape,
        fragment.project.alarms?.definitions ?? [],
        next.alarms?.definitions ?? [],
      );
    else if (object.shape.type === "text" && object.shape.alarmColor)
      assertAlarmColorPasteTarget(
        object.shape.alarmColor,
        fragment.project.alarms?.definitions ?? [],
        next.alarms?.definitions ?? [],
      );
  const references = new Map<string, string>();
  const importedSymbols: SymbolDefinition[] = [];
  for (const object of importedObjects)
    if (
      object.shape.type === "symbol" &&
      !references.has(object.shape.symbolId)
    ) {
      const symbolId = object.shape.symbolId;
      const source = fragment.project.symbols.find((s) => s.id === symbolId)!;
      const live = sameWorkspace
        ? next.symbols.find((s) => s.id === source.id)
        : undefined;
      if (live) references.set(source.id, live.id);
      else {
        const copy = renewOwnerIds(
          JSON.parse(JSON.stringify(source)) as SymbolDefinition,
        );
        importedSymbols.push(copy);
        references.set(source.id, copy.id);
      }
    }
  const usedAssets = new Set(
    [
      ...importedObjects,
      ...importedSymbols.flatMap((definition) => definition.objects),
    ].flatMap((object) =>
      object.shape.type === "image" ? [object.shape.assetId] : [],
    ),
  );
  for (const source of importedScreens)
    if (source.backgroundImage) usedAssets.add(source.backgroundImage.assetId);
  const assetReferences = new Map<string, string>();
  for (const asset of fragment.project.assets.filter((asset) =>
    usedAssets.has(asset.id),
  )) {
    const existing = next.assets.find((a) => a.sha256 === asset.sha256);
    const incoming = { ...asset, id: existing?.id ?? newId() };
    assetReferences.set(asset.id, registerAsset(next, incoming));
  }
  const from = fragment.project.localization?.defaultLocale ?? "ja";
  const to = next.localization?.defaultLocale ?? "ja";
  function remapWords(words: {
    text: string;
    textTranslations?: ProjectTranslations;
  }) {
    const other = to === "ja" ? "en" : "ja";
    const translation =
      from === to ? words.textTranslations?.[other] : words.text;
    if (from !== to) words.text = words.textTranslations?.[to] ?? words.text;
    const map = projectTranslation(next, translation ?? "");
    if (map) words.textTranslations = map;
    else delete words.textTranslations;
  }
  function remapStateRow(row: {
    text: string;
    textTranslations?: ProjectTranslations;
  }) {
    if (
      from !== to &&
      /[^\s\u0085]/u.test(row.text) &&
      !row.textTranslations?.[to]
    )
      throw new Error(
        `状態の文言「${row.text}」を貼り付けるには、コピー元で ${to} の訳を入力してください。`,
      );
    remapWords(row);
  }
  function remapReferences(object: ScreenObject) {
    const shape = object.shape;
    const words =
      shape.type === "text"
        ? shape
        : isAreaShape(shape)
          ? shape.label
          : undefined;
    if (words) {
      remapWords(words);
      for (const row of displayRows(words.stateDisplay ?? words.boolDisplay))
        remapStateRow(row);
    }
    if (shape.type === "eventList" && shape.title) remapWords(shape.title);
    if (shape.type === "table")
      for (const cells of shape.cells)
        for (const cell of cells)
          for (const row of displayRows(cell.boolDisplay)) remapStateRow(row);
    if (object.shape.type === "symbol") {
      object.shape.symbolId = references.get(object.shape.symbolId)!;
      const id = object.shape.symbolId;
      // 配置ごとの文言（#345）。コピーの後に宣言が消えた値は、行き先が無いので捨てる
      // （貼付けの前に `droppedPasteTexts` で数えて知らせる）。
      const declared = [...next.symbols, ...importedSymbols].find(
        (definition) => definition.id === id,
      )?.textArguments;
      for (const [argument, value] of Object.entries(
        object.shape.textValues ?? {},
      )) {
        if (declared?.some((item) => item.id === argument)) remapWords(value);
        else deleteTextValue(object, argument);
      }
    }
    if (object.shape.type === "image")
      object.shape.assetId = assetReferences.get(object.shape.assetId)!;
    if (object.shape.type === "screenView")
      object.shape.screenId = screenReferences.get(object.shape.screenId)!;
    if (object.shape.type === "pageList") {
      const framed = frameScreenIds(next.operatorFrame);
      const screenIds = object.shape.screenIds
        // 一緒に取り込む画面は、まだ `next.screens` に無くても並べられる。
        .map((id) => {
          const imported = screenReferences.get(id);
          return imported ?? (canList(next.screens, id) ? id : undefined);
        })
        .filter((id) => id !== undefined && !framed.has(id)) as string[];
      object.shape.screenIds = [...new Set(screenIds)];
    }
    if (
      object.shape.type === "navButton" &&
      object.shape.target?.kind === "screen"
    ) {
      const id = object.shape.target.screenId;
      const mapped =
        screenReferences.get(id) ??
        (hasPage(next.screens, id) ? id : undefined);
      // ヘッダー・フッターの画面は行き先にできないので、行き先を外す。
      if (mapped && !frameScreenIds(next.operatorFrame).has(mapped))
        object.shape.target = { kind: "screen", screenId: mapped };
      else delete object.shape.target;
    }
  }
  for (const definition of importedSymbols) {
    for (const object of definition.objects) remapReferences(object);
    next.symbols.push(definition);
  }
  for (const source of importedScreens) {
    for (const object of source.objects) remapReferences(object);
    if (source.backgroundImage)
      source.backgroundImage.assetId = assetReferences.get(
        source.backgroundImage.assetId,
      )!;
    next.screens.push(source);
  }
  const bounds = objects.map((o) => {
    const b = getBounds(o);
    return {
      left: o.x + b.x,
      top: o.y + b.y,
      right: o.x + b.x + b.width,
      bottom: o.y + b.y + b.height,
    };
  });
  const dx =
    command.center.x -
    (Math.min(...bounds.map((b) => b.left)) +
      Math.max(...bounds.map((b) => b.right))) /
      2 +
    (command.offset ?? 0);
  const dy =
    command.center.y -
    (Math.min(...bounds.map((b) => b.top)) +
      Math.max(...bounds.map((b) => b.bottom))) /
      2 +
    (command.offset ?? 0);
  const order = Math.max(-1, ...screen.objects.map((o) => o.order)) + 1;
  const placementIds = new Map(objects.map((object) => [object.id, newId()]));
  if ("groups" in screen)
    screen.groups.push(
      ...groups.map((group) => ({
        ...group,
        id: newId(),
        memberIds: group.memberIds.map((id) => placementIds.get(id)!),
      })),
    );
  [...objects]
    .sort((a, b) => a.order - b.order)
    .forEach((object, index) => {
      const copy = JSON.parse(JSON.stringify(object)) as ScreenObject;
      copy.id = placementIds.get(object.id)!;
      remapConnections(copy, placementIds);
      remapStateColor(copy, placementIds);
      copy.order = order + index;
      delete copy.folderId;
      copy.x += dx;
      copy.y += dy;
      remapReferences(copy);
      screen.objects.push(copy);
    });
}
