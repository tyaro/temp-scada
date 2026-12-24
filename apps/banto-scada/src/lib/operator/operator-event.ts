import type { SectionSelection } from "./conveyor";
import type { OperatorScreen } from "./operator-screens";
/** 埋め込みを開いたときに 1 度だけ渡す、開ける画面の一覧（#536 T3）。 */
export interface OperatorScreensEvent {
  type: "screens";
  projectId: string;
  projectRevision: number;
  screens: OperatorScreen[];
}
export type OperatorEvent =
  | ({
      type: "section-select" | "section-clear";
      projectId: string;
      screenId: string;
    } & SectionSelection)
  | { type: "screen"; projectId: string; screenId: string }
  | {
      type: "popup-open" | "popup-close";
      projectId: string;
      screenId: string;
      targetId: string;
      kind: "screen" | "equipment";
    };
