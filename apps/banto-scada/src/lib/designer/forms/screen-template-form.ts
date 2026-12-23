import type { EditCommand } from "../../editor";
import type { Project, ProjectLocale } from "../../project";
import type { ScreenTemplate } from "../../screen-template";

/**
 * 値の訳を入力する言語。Project が 2 言語を持つか、もう訳のある行があるときだけ
 * 欄を出す（1 言語の Project の表の幅を倍にしない）。
 */
export function templateTranslationLocale(
  project: Pick<Project, "localization">,
  template: ScreenTemplate,
): ProjectLocale | null {
  const used =
    (project.localization?.locales.length ?? 1) > 1 ||
    template.instances.some((row) => row.valueTranslations);
  if (!used) return null;
  return project.localization?.defaultLocale === "en" ? "ja" : "en";
}

/** 「ひな形の表の値」のフォームから、表の値をまとめて書くコマンドを作る。 */
export function screenTemplateFormCommand(
  data: Pick<FormData, "get">,
  context: {
    project: Pick<Project, "localization">;
    screenId: string;
    template: ScreenTemplate | undefined;
  },
): EditCommand {
  const { template } = context;
  if (!template) throw new Error("この画面はひな形ではありません");
  const read = (kind: "value" | "translation") =>
    Object.fromEntries(
      template.instances.map((row) => [
        row.id,
        Object.fromEntries(
          template.parameters.flatMap(({ name }) => {
            const value = data.get(`${kind}:${row.id}:${name}`);
            return typeof value === "string" ? [[name, value]] : [];
          }),
        ),
      ]),
    );
  const locale = templateTranslationLocale(context.project, template);
  return {
    type: "set-template-values",
    screenId: context.screenId,
    values: read("value"),
    ...(locale
      ? { translations: { locale, values: read("translation") } }
      : {}),
  };
}
