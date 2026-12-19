import { duplicateAutomation } from "../automations";
import type { Project } from "../project";
import type { ProjectCommand } from "./commands";

type AutomationCommand = Extract<
  ProjectCommand,
  {
    type:
      | "add-automation"
      | "update-automation"
      | "duplicate-automation"
      | "remove-automation";
  }
>;

/** 候補の Project だけを変える。検査は applyCommand（parseProject）に任せる。 */
export function applyAutomationCommand(
  next: Project,
  command: AutomationCommand,
): void {
  const automations = next.automations ?? [];
  const index = (id: string) => {
    const at = automations.findIndex((row) => row.id === id);
    if (at < 0) throw new Error("自動の処理が見つかりません");
    return at;
  };
  switch (command.type) {
    case "add-automation":
      automations.push(structuredClone(command.automation));
      break;
    case "update-automation":
      automations[index(command.automation.id)] = structuredClone(
        command.automation,
      );
      break;
    case "duplicate-automation": {
      const at = index(command.automationId);
      automations.splice(
        at + 1,
        0,
        duplicateAutomation(automations, automations[at], command.id),
      );
      break;
    }
    case "remove-automation":
      automations.splice(index(command.automationId), 1);
      break;
  }
  if (automations.length) next.automations = automations;
  else delete next.automations;
}
