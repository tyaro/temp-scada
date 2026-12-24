import { operatorFrameRole } from "../operator-frame";
import type { Project, ProjectLocale, Screen } from "../project";
import { enableProjectTranslation } from "../screen-localization";
import {
  checkTemplateEquipment,
  rewriteTemplateTexts,
  screenEquipmentIds,
  substituteTemplateText,
  type ScreenTemplate,
} from "../screen-template";
import type { ScreenTemplateCommand } from "./commands";
import { newId } from "./model-helpers";
import { unhandledCommand } from "./unhandled-command";

/** ひな形の中の `{名前}` をそのまま残す。 */
const keep = (name: string) => `{${name}}`;
const doubled = (brace: string) => brace + brace;

/**
 * 画面が埋込表示・画面切替ボタン・運転表示の枠で使われていれば、使用先を示して断る。
 * `ignoredOwner` は一緒に消える画面（その中の参照は数えない）。
 */
export function assertScreenUnused(
  project: Project,
  id: string,
  subject = "この画面",
  ignoredOwner?: string,
): void {
  const owners = project.screens.filter((owner) => owner.id !== ignoredOwner);
  const list = (names: string[]) =>
    `${names.slice(0, 5).join("、")}${names.length > 5 ? " ほか" : ""}`;
  const views = owners.flatMap((owner) =>
    owner.objects.flatMap((object) =>
      object.shape.type === "screenView" && object.shape.screenId === id
        ? [`${owner.name}／${object.name ?? "埋込画面"}`]
        : [],
    ),
  );
  if (views.length)
    throw new Error(
      `${subject}は埋込表示で使用中です：${list(views)}。先に参照配置を削除または変更してください。`,
    );
  const buttons = owners.flatMap((owner) =>
    owner.objects.flatMap((object) =>
      object.shape.type === "navButton" &&
      object.shape.target?.kind === "screen" &&
      object.shape.target.screenId === id
        ? [`${owner.name}／${object.name ?? "画面切替ボタン"}`]
        : [],
    ),
  );
  if (buttons.length)
    throw new Error(
      `${subject}は画面切替ボタンの行き先です：${list(buttons)}。先にボタンを削除するか行き先を変更してください。`,
    );
  const role = operatorFrameRole(project.operatorFrame, id);
  if (role)
    throw new Error(
      `${subject}は運転表示の${role}です。先に運転表示の設定で外してください。`,
    );
}

/** ほかの画面の「画面の一覧」に並んでいれば、使用先を示して断る。 */
function assertScreenUnlisted(
  project: Project,
  id: string,
  subject = "この画面",
  ignoredOwner?: string,
): void {
  const lists = project.screens.flatMap((owner) =>
    owner.id === ignoredOwner
      ? []
      : owner.objects.flatMap(({ shape, name }) =>
          shape.type === "pageList" && shape.screenIds.includes(id)
            ? [`${owner.name}／${name ?? "画面の一覧"}`]
            : [],
        ),
  );
  if (lists.length)
    throw new Error(
      `${subject}は画面の一覧に並んでいます：${lists.slice(0, 5).join("、")}${lists.length > 5 ? " ほか" : ""}。先に一覧から外してください。`,
    );
}

/** 画面（ひな形ならその行のページも）を消せるか確かめる。 */
export function assertScreenRemovable(project: Project, screen: Screen): void {
  assertScreenUnused(project, screen.id, undefined, screen.id);
  assertScreenUnlisted(project, screen.id, undefined, screen.id);
  screen.template?.instances.forEach((row, index) => {
    const subject = `このひな形の ${index + 1} 行目のページ`;
    assertScreenUnused(project, row.id, subject, screen.id);
    assertScreenUnlisted(project, row.id, subject, screen.id);
  });
}

/**
 * 引数の値の初期値。空にすると、`{名前}` だけを書いたタグ名や画面名が空になって
 * Project の検査に通らず、行や引数を足せなくなる。
 */
const initialValues = (template: ScreenTemplate) =>
  Object.fromEntries(template.parameters.map(({ name }) => [name, name]));

function checkParameterName(template: ScreenTemplate, name: string): void {
  if (!/^[A-Za-z][A-Za-z0-9_]{0,31}$/u.test(name))
    throw new Error(
      "引数の名前は、英字で始まる 32 文字までの英数字と _ にしてください",
    );
  if (template.parameters.some((parameter) => parameter.name === name))
    throw new Error(`引数「${name}」はもうあります`);
}

/** ひな形の画面と表の行の編集（#536 T1c、docs/design/editor/screen-template.md）。 */
export function applyScreenTemplateCommand(
  next: Project,
  screen: Screen,
  command: ScreenTemplateCommand,
): "finish" | "unchanged" {
  if (command.type === "make-screen-template") {
    if (screen.template) throw new Error("この画面はもうひな形です");
    assertScreenUnused(next, screen.id);
    // 普通の画面の `{`・`}` はただの文字。ひな形でも同じ表示になるように書き直す。
    rewriteTemplateTexts(screen, screen.name, (text) =>
      text.replace(/[{}]/gu, doubled),
    );
    // 最初の行は、画面にもとからある機器自身へ対応させる（同じ表示・同じ書込み先）。
    const equipment = screenEquipmentIds(screen);
    screen.template = {
      parameters: [],
      instances: [
        {
          id: newId(),
          values: {},
          ...(equipment.length
            ? { equipment: Object.fromEntries(equipment.map((id) => [id, id])) }
            : {}),
        },
      ],
    };
    return "finish";
  }
  const template = screen.template;
  if (!template) throw new Error("この画面はひな形ではありません");
  if (command.type === "clear-screen-template") {
    if (template.instances.length)
      throw new Error("表の行をすべて消してから、普通の画面に戻してください");
    rewriteTemplateTexts(screen, screen.name, (text) =>
      substituteTemplateText(text, keep),
    );
    delete screen.template;
    return "finish";
  }
  if (command.type === "add-template-parameter") {
    checkParameterName(template, command.name);
    if (template.parameters.length >= 16)
      throw new Error("引数は 16 件までです");
    template.parameters.push({ name: command.name });
    for (const row of template.instances)
      row.values[command.name] = command.name;
    return "finish";
  }
  if (
    command.type === "rename-template-parameter" ||
    command.type === "remove-template-parameter"
  ) {
    const { name } = command;
    const index = template.parameters.findIndex((item) => item.name === name);
    if (index < 0) throw new Error("引数が見つかりません");
    const renamed =
      command.type === "rename-template-parameter" ? command.newName : null;
    if (renamed === name) return "unchanged";
    if (renamed !== null) checkParameterName(template, renamed);
    rewriteTemplateTexts(screen, screen.name, (text) =>
      substituteTemplateText(
        text,
        (used) => {
          if (used !== name) return keep(used);
          if (renamed === null)
            throw new Error(
              `引数「${name}」を使っています。先に {${name}} を消してください`,
            );
          return keep(renamed);
        },
        undefined,
        doubled,
      ),
    );
    if (renamed === null) template.parameters.splice(index, 1);
    else template.parameters[index] = { name: renamed };
    const move = (values: Record<string, string>) => {
      if (!Object.hasOwn(values, name)) return;
      if (renamed !== null) values[renamed] = values[name];
      delete values[name];
    };
    for (const row of template.instances) {
      move(row.values);
      for (const values of Object.values(row.valueTranslations ?? {}))
        move(values);
      dropEmptyTranslations(row);
    }
    return "finish";
  }
  if (command.type === "add-template-row") {
    checkRowLimit(template);
    template.instances.push({
      id: newId(),
      values: initialValues(template),
      ...(command.equipment ? { equipment: { ...command.equipment } } : {}),
    });
    dropEmptyEquipment(template);
    if (command.equipment) checkTemplateEquipment(next, screen);
    return "finish";
  }
  if (command.type === "set-template-equipment") {
    const { equipmentId, targets } = command;
    if (!next.equipment?.some((item) => item.id === equipmentId))
      throw new Error("機器が見つかりません");
    template.sharedEquipment = (template.sharedEquipment ?? []).filter(
      (id) => id !== equipmentId,
    );
    if (targets === "shared") template.sharedEquipment.push(equipmentId);
    for (const row of template.instances) {
      const equipment = { ...row.equipment };
      delete equipment[equipmentId];
      if (targets && targets !== "shared" && targets[row.id])
        equipment[equipmentId] = targets[row.id];
      row.equipment = equipment;
    }
    dropEmptyEquipment(template);
    if (targets) checkTemplateEquipment(next, screen);
    return "finish";
  }
  if (command.type === "import-template-rows") {
    for (const given of command.rows) {
      let row: ScreenTemplate["instances"][number];
      if (given.rowId === null) {
        checkRowLimit(template);
        row = { id: newId(), values: initialValues(template) };
        template.instances.push(row);
      } else row = findRow(template, given.rowId);
      Object.assign(row.values, given.values);
      if (given.translations)
        setTranslations(
          next,
          row,
          given.translations.locale,
          given.translations.values,
        );
      row.equipment = Object.fromEntries(
        Object.entries({ ...row.equipment, ...given.equipment }).filter(
          ([, id]) => id,
        ),
      );
    }
    dropEmptyEquipment(template);
    checkTemplateEquipment(next, screen);
    return command.rows.length ? "finish" : "unchanged";
  }
  if (command.type === "set-template-values") {
    const before = JSON.stringify(
      template.instances.map((row) => row.equipment ?? {}),
    );
    for (const [rowId, given] of Object.entries(command.equipment ?? {})) {
      const row = findRow(template, rowId);
      row.equipment = Object.fromEntries(
        Object.entries({ ...row.equipment, ...given }).filter(([, id]) => id),
      );
    }
    if (
      before !==
      JSON.stringify(template.instances.map((row) => row.equipment ?? {}))
    )
      checkTemplateEquipment(next, screen);
    dropEmptyEquipment(template);
    for (const [rowId, values] of Object.entries(command.values))
      Object.assign(findRow(template, rowId).values, values);
    const { translations } = command;
    if (translations) {
      for (const [rowId, values] of Object.entries(translations.values))
        setTranslations(
          next,
          findRow(template, rowId),
          translations.locale,
          values,
        );
    }
    return "finish";
  }
  const row = findRow(template, command.rowId);
  const index = template.instances.indexOf(row);
  if (command.type === "set-template-hidden") {
    const ids = new Set(command.objectIds);
    if (screen.objects.filter(({ id }) => ids.has(id)).length !== ids.size)
      throw new Error("部品が見つかりません");
    const hidden = new Set(row.hiddenObjectIds);
    for (const id of ids)
      if (command.hidden) hidden.add(id);
      else hidden.delete(id);
    // 並びはひな形の部品の順（隠す順番で保存の形が変わらない）。
    row.hiddenObjectIds = screen.objects
      .map(({ id }) => id)
      .filter((id) => hidden.has(id));
    if (!row.hiddenObjectIds.length) delete row.hiddenObjectIds;
    return "finish";
  }
  if (command.type === "duplicate-template-row") {
    checkRowLimit(template);
    template.instances.splice(index + 1, 0, {
      ...structuredClone(row),
      id: newId(),
      ...(command.equipment ? { equipment: { ...command.equipment } } : {}),
    });
    dropEmptyEquipment(template);
    if (command.equipment) checkTemplateEquipment(next, screen);
    return "finish";
  }
  if (command.type === "remove-template-row") {
    assertScreenUnused(next, row.id, `${index + 1} 行目のページ`);
    assertScreenUnlisted(next, row.id, `${index + 1} 行目のページ`);
    template.instances.splice(index, 1);
    return "finish";
  }
  if (command.type === "move-template-row") {
    const to = index + (command.direction === "up" ? -1 : 1);
    if (to < 0 || to >= template.instances.length) return "unchanged";
    template.instances.splice(index, 1);
    template.instances.splice(to, 0, row);
    return "finish";
  }
  return unhandledCommand(command);
}

function checkRowLimit(template: ScreenTemplate): void {
  if (template.instances.length >= 100)
    throw new Error("表の行は 100 件までです");
}

function findRow(template: ScreenTemplate, id: string) {
  const row = template.instances.find((item) => item.id === id);
  if (!row) throw new Error("表の行が見つかりません");
  return row;
}

/** 空の `equipment`・`sharedEquipment` は保存しない（schema は 1 件以上）。 */
function dropEmptyEquipment(template: ScreenTemplate) {
  if (!template.sharedEquipment?.length) delete template.sharedEquipment;
  for (const row of template.instances)
    if (!Object.keys(row.equipment ?? {}).length) delete row.equipment;
}

/** 行の訳のうち、書いた引数だけを変える。空の文字は「訳なし」（元の値を使う）。 */
function setTranslations(
  next: Project,
  row: ScreenTemplate["instances"][number],
  locale: ProjectLocale,
  values: Record<string, string>,
) {
  if (Object.values(values).some((value) => value !== ""))
    enableProjectTranslation(next);
  row.valueTranslations = {
    ...row.valueTranslations,
    [locale]: Object.fromEntries(
      Object.entries({ ...row.valueTranslations?.[locale], ...values }).filter(
        ([, value]) => value !== "",
      ),
    ),
  };
  dropEmptyTranslations(row);
}

function dropEmptyTranslations(row: ScreenTemplate["instances"][number]) {
  if (!row.valueTranslations) return;
  for (const locale of Object.keys(row.valueTranslations) as ProjectLocale[])
    if (!Object.keys(row.valueTranslations[locale] ?? {}).length)
      delete row.valueTranslations[locale];
  if (!Object.keys(row.valueTranslations).length) delete row.valueTranslations;
}
