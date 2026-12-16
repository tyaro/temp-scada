import "@banto/theme/css";
import { applyTheme, applyDensity, applyPreset } from "@banto/theme";
import { mount, unmount } from "svelte";
import { createOperationHost } from "./lib/operation-faceplate";
export { outcomeText } from "./lib/operation";
import RuntimeOperator from "./native/runtime/RuntimeOperator.svelte";
import { readProjectFile } from "./lib/project-package";
import {
  setAlarmViewOverride,
  setAlarmViewProject,
  setAlarmViewSnapshot,
} from "./lib/alarm-view-state.svelte";
import {
  browserAlarmView,
  type BrowserAlarmDisplay,
} from "./lib/browser-alarms";
import type { ReadSource } from "./lib/designer/controllers/read-presentation.svelte";

// Supply only single-equipment operations when the server grants access.
export async function open(
  target: HTMLElement,
  file: Blob,
  message: (text: string) => void,
  access?: {
    digest: string;
    invoke: (
      command: string,
      args?: Record<string, unknown>,
    ) => Promise<unknown>;
  },
) {
  applyTheme("dark");
  applyDensity("standard");
  applyPreset("standard");
  const candidate = await readProjectFile(file);
  const showAlarms = (display?: BrowserAlarmDisplay) => {
    const { snapshot, override } = browserAlarmView(display);
    setAlarmViewSnapshot(snapshot);
    setAlarmViewOverride(override);
  };
  setAlarmViewProject(candidate.project);
  showAlarms();
  let latest: unknown;
  let receive: ((value: unknown) => void) | undefined;
  const readSource: ReadSource = {
    subscribe(_, begin) {
      // Each poll is a complete snapshot, including after the native subscription restarts.
      receive = (value) => {
        const delivery = begin();
        if (!value) delivery.close();
        else if (!delivery.receive(value)) delivery.fail();
      };
      receive(latest);
      return () => {
        receive = undefined;
      };
    },
  };
  try {
    const component = mount(RuntimeOperator, {
      target,
      props: {
        ...candidate,
        readSource,
        onmessage: message,
        operations: access
          ? {
              ...createOperationHost(
                access.invoke,
                candidate.project.manifest.projectId,
                access.digest,
              ),
              browser: true,
            }
          : undefined,
      },
    });
    return {
      refresh(value: unknown, alarms?: BrowserAlarmDisplay) {
        latest = value;
        showAlarms(alarms);
        receive?.(value);
      },
      picker(origin: HTMLElement) {
        component.showEquipmentPicker(origin);
      },
      close() {
        void unmount(component).finally(() => candidate.store.dispose());
      },
    };
  } catch (error) {
    candidate.store.dispose();
    throw error;
  }
}
