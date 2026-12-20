export type OperatorEvent =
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
