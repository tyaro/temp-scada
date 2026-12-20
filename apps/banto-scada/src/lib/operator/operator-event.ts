import type { SectionSelection } from "./conveyor";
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
