import "@banto/theme/css";
import { applyTheme, applyDensity, applyPreset } from "@banto/theme";
import { appLanguage, type DisplayLocale } from "./lib/localization.svelte";
import { createLocalUiSettings } from "@banto/admin-core";
import {
  releaseLanguage,
  usePersonalLanguage,
  useTerminalLocale,
  type PersonalLanguage,
} from "./lib/display-language.svelte";
import type { OperatorEvent } from "./lib/operator/operator-event";
import { writable } from "svelte/store";
import type { SectionArrays } from "./lib/operator/conveyor";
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
  embed?: {
    screenId?: string;
    locale: DisplayLocale;
    theme: "light" | "dark";
    notify: (event: OperatorEvent) => void;
  },
  terminal?: { id: string; personal?: PersonalLanguage },
) {
  // An embedded diagram follows its host page. Otherwise the language belongs to
  // this origin's registered terminal, never to another registration.
  releaseLanguage();
  if (embed) appLanguage.locale = embed.locale;
  else if (
    terminal &&
    (await useTerminalLocale(createLocalUiSettings(), terminal.id, message))
  )
    await usePersonalLanguage(terminal.personal, message);
  applyTheme(embed?.theme ?? "dark");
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
  const sectionArrays = writable<SectionArrays>({});
  let latest: unknown;
  let receive: ((value: unknown) => void) | undefined;
  const readSource: ReadSource = {
    subscribe(_, begin) {
      // Both transports deliver a complete view here, including after reconnection.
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
    if (
      embed?.screenId &&
      !candidate.project.screens.some(
        (s) =>
          s.id === embed.screenId &&
          s.id !== candidate.project.operatorFrame?.headerScreenId &&
          s.id !== candidate.project.operatorFrame?.footerScreenId,
      )
    ) {
      throw new Error("指定された工程画面を開けません。");
    }
    const component = mount(RuntimeOperator, {
      target,
      props: {
        ...candidate,
        sectionArrays,
        initialScreenId: embed?.screenId,
        onoperatorevent: embed?.notify,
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
      refresh(
        value: unknown,
        alarms?: BrowserAlarmDisplay,
        arrays?: SectionArrays,
      ) {
        sectionArrays.set(arrays ?? {});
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
