import { setScreenTranslation } from "../screen-localization";
import type { Project, Screen } from "../project";
import { isScreenTemplateCommand, type ScreenCommand } from "./commands";
import {
  newId,
  registerAsset,
  renewOwnerIds,
  screenName,
} from "./model-helpers";
import {
  applyScreenTemplateCommand,
  assertScreenRemovable,
} from "./screen-template-handler";
import { unhandledCommand } from "./unhandled-command";

/** Only reorder at an edge bypasses finish, preserving the existing no-op path. */
export function applyScreenCommand(
  next: Project,
  command: ScreenCommand,
): "finish" | "unchanged" {
  if (command.type === "create-screen") {
    next.screens.push({
      id: newId(),
      name: screenName(command.name),
      width: command.width,
      height: command.height,
      background: command.background ?? "#ffffff",
      objects: [],
      folders: [],
      groups: [],
    });
    return "finish";
  }
  const targetScreen = next.screens.find((s) => s.id === command.screenId);
  if (!targetScreen) throw new Error("画面が見つかりません");
  const screen = targetScreen;
  if (isScreenTemplateCommand(command))
    return applyScreenTemplateCommand(next, screen, command);
  if (command.type === "set-background-image") {
    if (command.image === null) {
      if (command.asset)
        throw new Error("背景解除と資産登録は同時に指定できません");
      delete targetScreen!.backgroundImage;
    } else {
      // UI command values may be Svelte proxies; copy the known nested crop as data.
      const image = {
        ...command.image,
        ...(command.image.crop ? { crop: { ...command.image.crop } } : {}),
      };
      if (command.asset) {
        if (command.asset.id !== image.assetId)
          throw new Error("背景画像と登録資産のIDが一致しません");
        image.assetId = registerAsset(next, command.asset);
      }
      targetScreen!.backgroundImage = image;
    }
    return "finish";
  }
  if (command.type === "update-screen") {
    if (command.translatedName !== undefined)
      setScreenTranslation(next, screen, command.translatedName);
    if (command.background !== undefined)
      Object.assign(screen, { background: command.background });
    if (command.lineHops === false) delete (screen as Screen).lineHops;
    else if (command.lineHops !== undefined)
      Object.assign(screen, { lineHops: command.lineHops });
    Object.assign(screen, {
      name: screenName(command.name),
      width: command.width,
      height: command.height,
    });
    return "finish";
  }
  if (command.type === "reorder-screen") {
    const from = next.screens.findIndex((item) => item.id === screen.id);
    const to =
      command.direction === "up"
        ? Math.max(0, from - 1)
        : Math.min(next.screens.length - 1, from + 1);
    if (from === to) return "unchanged";
    const [item] = next.screens.splice(from, 1);
    next.screens.splice(to, 0, item);
    return "finish";
  }
  if (command.type === "duplicate-screen") {
    const copy = renewOwnerIds(JSON.parse(JSON.stringify(screen)) as Screen);
    // ひな形の複製は引数の宣言だけを写し、行（ページ）は写さない。長い名前は、
    // `{名前}` の途中で切らないようにそのまま使う。
    if (copy.template) copy.template.instances = [];
    if (!copy.template || screen.name.length <= 196)
      copy.name = screen.name.slice(0, 196) + " コピー";
    next.screens.push(copy);
    return "finish";
  }
  if (command.type === "remove-screen") {
    if (next.screens.length === 1)
      throw new Error("最後の画面は削除できません");
    assertScreenRemovable(next, screen);
    next.screens = next.screens.filter((s) => s.id !== screen.id);
    return "finish";
  }
  return unhandledCommand(command);
}
