export interface SectionEvent {
  type: "section-select" | "section-clear";
  projectId: string;
  screenId: string;
  objectId: string;
  section: number;
  acquisition: string | null;
  cargo: { date: string; number: string } | null;
}
export function matchesSectionDetail(
  requested: SectionEvent | null,
  current: SectionEvent | null,
  detail: { date: string; number: string } | null,
): boolean;
export type OperatorEvent =
  | SectionEvent
  | { type: "screen"; projectId: string; screenId: string }
  | {
      type: "popup-open" | "popup-close";
      projectId: string;
      screenId: string;
      kind: "screen" | "equipment";
      targetId: string;
    };

export function mountOperator(
  target: HTMLElement,
  options?: {
    screenId?: string;
    locale?: "ja" | "en";
    theme?: "light" | "dark";
    onEvent?: (event: OperatorEvent) => void;
  },
): { destroy(): void };
