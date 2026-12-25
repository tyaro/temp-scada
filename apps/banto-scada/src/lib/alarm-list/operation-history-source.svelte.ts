import { getContext, onMount, setContext, untrack } from "svelte";
import {
  createEventReader,
  EMPTY_EVENT_READ,
  type EventReaderState,
} from "../event-reader";
import type { OperationHistoryHost } from "../operation-history";
import { readOperationList, type OperationListRead } from "../operation-list";
import type { Project } from "../project";
import type { TagHistoryHost } from "../tag-history";
import type { TagoutHost } from "../tagout";

/**
 * 画面に置く「操作履歴」の行。Runtime の窓に 1 つ作り、置いた部品のすべてが同じ行を見る。
 * 見えている部品がある間だけ読み、無くなれば行を捨てる。
 * 仕様: docs/design/graphics/event-list-part.md の「行を共有する範囲」
 */
export interface OperationHistorySource {
  /** 照会先の印。Project・利用者・札の server が替わるたびに別のものになる。前の印の行は見せない。 */
  readonly owner: object;
  readonly state: EventReaderState<OperationListRead>;
  /** 札の履歴も混ぜるか。 */
  readonly withTags: boolean;
  /** 部品が見えている間、読み続けさせる。返る関数で終える。 */
  watch(): () => void;
}

/** 部品の初期化中に呼ぶ（`$effect` を持つ）。返る `signal` は、この端末の書込みの後に呼ぶ。 */
export function provideOperationHistory(options: {
  history: OperationHistoryHost;
  /** 札の履歴。無ければ操作の行だけを出す（ブラウザの運転端末）。 */
  tags?: {
    host: TagHistoryHost & Pick<TagoutHost, "onChange">;
    /** 札の照会先の server（起動ごと）とこの端末の印。分からなければ null。 */
    server: () => Promise<string | null>;
  };
  project: () => Project | undefined;
  /** 見ている利用者とログインの印。 */
  viewer: () => string;
}): { signal(): void } {
  const { tags } = options;
  let watchers = $state(0);
  const project = $derived(options.project());
  const viewer = $derived(options.viewer());
  /** 札の server が替わるたびに進める（A → B → A と戻っても、前の行と応答を使わない）。 */
  let link = $state(0);
  let known: string | null = null;
  let asked = 0;
  /** つながらない間（null）は替わったと見ない。戻ったときに同じ印なら続きとして扱う。 */
  async function server() {
    const mine = ++asked;
    const next = tags ? await tags.server() : null;
    if (mine === asked && next !== null && next !== known) {
      if (known !== null) link += 1;
      known = next;
    }
    return next;
  }
  const owner = $derived({ project, viewer, link });
  let answer = $state.raw<{
    owner: object;
    state: EventReaderState<OperationListRead>;
  } | null>(null);
  let reread: (() => void) | null = null;
  const signal = () => reread?.();
  const watching = $derived(watchers > 0);
  $effect(() => {
    const target = owner;
    const shown = target.project;
    if (!watching || !shown) return;
    const reader = createEventReader<OperationListRead>({
      read: () =>
        readOperationList({
          history: options.history,
          tags: tags && { host: tags.host, server },
          project: shown,
        }),
      hides: (error) =>
        [
          "runtimeOnly",
          "project_changed",
          "unauthorized",
          "forbidden",
        ].includes(error as string),
      onchange: (state) => (answer = { owner: target, state }),
    });
    reread = reader.signal;
    return () => {
      reader.dispose();
      reread = null;
      answer = null;
    };
  });
  // 札か server のつながりが変わった知らせ。受けられなくても、定期の読み直しで追い付く。
  $effect(() => {
    if (!watching || !tags) return;
    let stopped = false;
    let stop: (() => void) | undefined;
    const changed = () => {
      server().catch(() => {});
      signal();
    };
    tags.host.onChange(changed).then(
      (unlisten) => {
        if (stopped) unlisten();
        else stop = unlisten;
      },
      () => {},
    );
    return () => {
      stopped = true;
      stop?.();
    };
  });
  onMount(() => {
    const visible = () => {
      if (!document.hidden) signal();
    };
    document.addEventListener("visibilitychange", visible);
    return () => document.removeEventListener("visibilitychange", visible);
  });

  setContext<OperationHistorySource>(key, {
    get owner() {
      return owner;
    },
    get state() {
      return answer?.owner === owner ? answer.state : EMPTY_EVENT_READ;
    },
    withTags: !!tags,
    watch() {
      untrack(() => (watchers += 1));
      return () => untrack(() => (watchers -= 1));
    },
  });
  return { signal };
}
const key = Symbol("operation history");

/** Editor: 操作の記録は Runtime だけが持つので、置いた一覧に「Runtime で表示します」と出させる。 */
export function noteOperationHistoryInRuntime(): void {
  setContext(key, null);
}

/** null は Editor。無ければ、この端末では操作履歴を読めない（操作権限の無いブラウザの運転端末）。 */
export function getOperationHistory():
  OperationHistorySource | null | undefined {
  return getContext<OperationHistorySource | null | undefined>(key);
}
