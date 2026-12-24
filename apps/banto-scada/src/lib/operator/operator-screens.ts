import type { Project, ProjectTranslations } from "../project";
import { expandProject } from "../screen-template";

/** 運転表示で開ける画面の 1 件（#536 T3）。`scada-model screens` の行と同じ形。 */
export interface OperatorScreen {
  /** `screenId` に渡す値。ひな形のページは表の行の id。 */
  id: string;
  name: string;
  nameTranslations?: ProjectTranslations;
  /** 元のひな形の画面の id。普通の画面は `null`。 */
  templateId: string | null;
}

/**
 * 保存した形の Project から、開ける画面を表示の順に並べる。運転表示の枠（ヘッダー・
 * フッター）はページとして開けないので除く。
 */
export function operatorScreens(saved: Project): OperatorScreen[] {
  const templates = new Map(
    saved.screens.flatMap((screen) =>
      (screen.template?.instances ?? []).map((row) => [row.id, screen.id]),
    ),
  );
  const project = expandProject(saved);
  const frame = project.operatorFrame;
  return project.screens
    .filter(
      ({ id }) => id !== frame?.headerScreenId && id !== frame?.footerScreenId,
    )
    .map(({ id, name, nameTranslations }) => ({
      id,
      name,
      ...(nameTranslations ? { nameTranslations } : {}),
      templateId: templates.get(id) ?? null,
    }));
}
