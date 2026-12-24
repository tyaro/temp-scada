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

/** A page that can be opened with `screenId`, in display order. */
export interface OperatorScreen {
  id: string;
  /** In the Project's default language. */
  name: string;
  nameTranslations?: Partial<Record<"ja" | "en", string>>;
  /** The template the page comes from; null for an ordinary screen. */
  templateId: string | null;
}

export function mountOperator(
  target: HTMLElement,
  options?: {
    screenId?: string;
    locale?: "ja" | "en";
    theme?: "light" | "dark";
    onEvent?: (event: OperatorEvent) => void;
    /** Called each time the diagram loads its Project. */
    onScreens?: (list: {
      projectId: string;
      projectRevision: number;
      screens: OperatorScreen[];
    }) => void;
  },
): { destroy(): void };
