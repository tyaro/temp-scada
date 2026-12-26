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
import type {
  OperatorEvent,
  OperatorScreensEvent,
} from "./lib/operator/operator-event";
import { operatorScreens } from "./lib/operator/operator-screens";
import { writable } from "svelte/store";
import type { SectionArrays } from "./lib/operator/conveyor";
import { mount, unmount } from "svelte";
import { createOperationHost } from "./lib/operation-faceplate";
import { createOperationHistoryHost } from "./lib/operation-history";
export { outcomeText } from "./lib/operation";
import RuntimeOperator from "./native/runtime/RuntimeOperator.svelte";
import { readProjectFile } from "./lib/project-package";
import { expandProject } from "./lib/screen-template";
import {
  setAlarmViewOverride,
  setAlarmViewProject,
  setAlarmViewSnapshot,
} from "./lib/alarm-view-state.svelte";
import {
  browserAlarmRowText,
  browserAlarmView,
  type BrowserAlarmDisplay,
} from "./lib/browser-alarms";
import {
  createBrowserAlarmHistory,
  type BrowserAlarmHistoryRead,
} from "./lib/browser-alarm-history.svelte";
import type { ReadSource } from "./lib/designer/controllers/read-presentation.svelte";

type Terminal = { id: string; personal?: PersonalLanguage };

// The language belongs to this origin's registered terminal, never to another
// registration.
async function restoreLanguage(
  terminal: Terminal | undefined,
  message: (text: string) => void,
) {
  releaseLanguage();
  if (
    terminal &&
    (await useTerminalLocale(createLocalUiSettings(), terminal.id, message))
  )
    await usePersonalLanguage(terminal.personal, message);
}

/** The language of the list of alarms outside the diagram. It stays the one the
 * diagram's switch changes, so read it again after the diagram closed. */
export const listLanguage = {
  restore: restoreLanguage,
  locale: () => appLanguage.locale,
  text: (row: Parameters<typeof browserAlarmRowText>[0]) =>
    browserAlarmRowText(row, appLanguage.locale),
};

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
    notify: (event: OperatorEvent | OperatorScreensEvent) => void;
  },
  terminal?: Terminal,
  /** The newest page of the alarm history; throws an Error of the refusal's code. */
  readAlarmHistory?: BrowserAlarmHistoryRead,
) {
  // An embedded diagram follows its host page.
  await restoreLanguage(embed ? undefined : terminal, message);
  if (embed) appLanguage.locale = embed.locale;
  applyTheme(embed?.theme ?? "dark");
  applyDensity("standard");
  applyPreset("standard");
  // 運転端末は編集しないので、画面のひな形（#536）を展開した Project だけを持つ。
  const read = await readProjectFile(file);
  const candidate = { ...read, project: expandProject(read.project) };
  // 指定の画面を開けないときも、呼び出し側が一覧から選び直せるように先に渡す。
  embed?.notify({
    type: "screens",
    projectId: read.project.manifest.projectId,
    projectRevision: read.project.manifest.projectRevision,
    screens: operatorScreens(read.project, candidate.project),
  });
  const alarmHistory =
    readAlarmHistory &&
    createBrowserAlarmHistory(
      readAlarmHistory,
      candidate.project.manifest.projectId,
    );
  const showAlarms = (display?: BrowserAlarmDisplay) => {
    const { snapshot, override } = browserAlarmView(display);
    setAlarmViewSnapshot(snapshot);
    setAlarmViewOverride(override);
    alarmHistory?.receive(display);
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
        alarmHistory: alarmHistory?.options,
        operationHistory: access && createOperationHistoryHost(access.invoke),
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
