<script lang="ts">
  import { readable, type Readable } from "svelte/store";
  import type { SectionArrays } from "../../lib/operator/conveyor";
  import type { OperatorEvent } from "../../lib/operator/operator-event";
  import { untrack, type Snippet } from "svelte";
  import { provideAlarmHistory } from "../../lib/alarm-list/alarm-history-source.svelte";
  import OperatorView from "../../lib/operator/OperatorView.svelte";
  import { operatorStartScreen } from "../../lib/operator/operator-layout";
  import {
    createReadPresentationController,
    type ReadSource,
  } from "../../lib/designer/controllers/read-presentation.svelte";
  import type { AssetStore } from "../../lib/image-assets";
  import type { Project } from "../../lib/project";
  import { provideOperationHistory } from "../../lib/alarm-list/operation-history-source.svelte";
  import {
    notifyingOperationHost,
    type OperationHost,
  } from "../../lib/operation-faceplate";
  import type { OperationHistoryHost } from "../../lib/operation-history";
  import type { LiveTrendHost } from "../../lib/history/live-trend-state.svelte";
  import type { TagoutDisplay } from "../../lib/tagout-marks";

  /**
   * The operator view of the startup Project, filling the Runtime window
   * below the top bar (Runtime mode design §6-4). The Project is fixed for the
   * life of the window; nothing here edits it.
   */
  let {
    initialScreenId,
    sectionArrays = readable<SectionArrays>({}),
    onoperatorevent,
    project,
    store,
    readSource,
    onmessage,
    onopentrend,
    onretiretrend,
    onopenalarms,
    onopenoperations,
    onsilencebuzzer,
    overlays,
    operations,
    tagout,
    live,
    alarmHistory,
    operationHistory,
  }: {
    initialScreenId?: string;
    sectionArrays?: Readable<SectionArrays>;
    onoperatorevent?: (event: OperatorEvent) => void;
    project: Project;
    store: AssetStore;
    readSource?: ReadSource;
    onmessage: (message: string) => void;
    onopentrend?: (screenId: string, objectId: string, token?: object) => void;
    onretiretrend?: (token: object) => void;
    onopenalarms?: () => void;
    onopenoperations?: () => void;
    onsilencebuzzer?: () => void;
    /** The alarm list, alarm settings and history windows (top bar's entries). */
    overlays?: Snippet;
    /** 機器の小窓の操作の行（段階3の運転操作 §8）。 */
    operations?: OperationHost;
    /** 札の写し（上端の写し、#315 T4b）。工程図の印と画面の上の入力の押せなさ。 */
    tagout?: TagoutDisplay;
    /** トレンドの常時表示（#359 L4c、主画面の配置だけ）。 */
    live?: LiveTrendHost;
    /** 画面に置く警報の履歴（ブラウザの運転端末。Runtime の窓は外側で渡す）。 */
    alarmHistory?: Parameters<typeof provideAlarmHistory>[0];
    /** 画面に置く操作履歴（操作権限のあるブラウザの運転端末）。札の履歴は混ぜない。 */
    operationHistory?: OperationHistoryHost;
  } = $props();

  const history = untrack(() => alarmHistory);
  if (history) provideAlarmHistory(history);
  const written = untrack(() => operationHistory);
  const operationRows =
    written &&
    provideOperationHistory({
      history: written,
      project: () => project,
      // 利用者・権限・端末が変わると、殻が工程図を閉じて開き直す。
      viewer: () => "",
    });

  let view = $state<{ showEquipmentPicker: (origin: HTMLElement) => void }>();
  /** 運転表示に出す画面があるか（Runtime 上端の「機器一覧」の有効判定に使う）。 */
  export function hasScreen(): boolean {
    return !!start;
  }
  /** 機器一覧（Runtime 上端）から機器の検索を開く。 */
  export function showEquipmentPicker(origin: HTMLElement) {
    view?.showEquipmentPicker(origin);
  }

  const readPresentation = createReadPresentationController(
    () => project,
    () => readSource,
  );
  const readContext = $derived(readPresentation.context);
  // 確認の小窓は、開いたときの読取りの Hub（server の起動・Hub・世代）を
  // 要求に載せ、確認の間に変われば閉じる（§7.1 の 7）。
  const boundOperations = $derived(
    operations
      ? {
          ...(operationRows
            ? notifyingOperationHost(operations, operationRows.signal)
            : operations),
          hub: () => readContext.hub,
        }
      : undefined,
  );
  const images = $derived(
    new Map(
      project.assets.map((asset) => [
        asset.id,
        {
          url: store.url(asset.sha256),
          width: asset.width,
          height: asset.height,
        },
      ]),
    ),
  );
  // 開始画面は運転表示の設定に従う（Designer の画面は無いので先頭の画面へ）。
  const start = $derived(
    initialScreenId ??
      operatorStartScreen(project.operatorFrame, project.screens, ""),
  );
</script>

{#if start}
  <OperatorView
    bind:this={view}
    {project}
    startScreenId={start}
    {onoperatorevent}
    {sectionArrays}
    {images}
    readings={readContext.readings}
    equipmentContext={readContext.equipmentContext}
    {onmessage}
    {onopentrend}
    {onretiretrend}
    {onopenalarms}
    {onopenoperations}
    {onsilencebuzzer}
    overlay={overlays}
    operations={boundOperations}
    {tagout}
    {live}
  />
{:else}
  <p class="runtime-empty" role="status">
    運転表示に出せる画面がありません（ヘッダー・フッター以外の画面が要ります）。
  </p>
  {@render overlays?.()}
{/if}

<style>
  .runtime-empty {
    margin: 24px;
    color: var(--banto-text);
  }
</style>
