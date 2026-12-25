<script lang="ts">
  import { readable, type Readable } from "svelte/store";
  import type { SectionArrays } from "./conveyor";
  import { displayProject, displayEquipment } from "../project-display";
  import { provideDisplayLocale, provideShapeLanguage } from "./shape-language";
  import type { OperatorEvent } from "./operator-event";
  import { screenDisplayName } from "../screen-localization";
  import * as m from "../paraglide/messages.js";
  import {
    chooseLanguageTarget,
    chooseLocale,
    languageTarget,
  } from "../display-language.svelte";
  import {
    appLanguage,
    isDisplayLocale,
    type DisplayLocale,
  } from "../localization.svelte";
  import { onDestroy, onMount, untrack, type Snippet } from "svelte";
  import { hasVisibleLayerAbove } from "@banto/ui";
  import ConveyorSections from "./ConveyorSections.svelte";
  import Renderer from "../Renderer.svelte";
  import PreviewFullscreen from "../designer/PreviewFullscreen.svelte";
  import PreviewPopups from "../designer/PreviewPopups.svelte";
  import type { NavTarget, Project, Screen } from "../project";
  import type { TagReadings } from "../tag-presentation";
  import type { EquipmentContext } from "../symbol-slots";
  import type { PressWriteRequest } from "../press-write";
  import { batchTable } from "../operation-batch";
  import {
    tableSelectionKey,
    toggleTableRow,
    type TablePlacement,
  } from "../table-batch-run";
  import type {
    OperationHost,
    OperationPlacement,
  } from "../operation-faceplate";
  import {
    canGoBack,
    canGoForward,
    currentScreen,
    goBack,
    goForward,
    pushScreen,
    startHistory,
  } from "./operator-history";
  import { operatorLayout, type Box } from "./operator-layout";
  import { createPrintSheet } from "./print-sheet";
  import type { LiveTrendHost } from "../history/live-trend-state.svelte";
  import type { TagoutDisplay } from "../tagout-marks";

  /**
   * 運転表示。枠（ヘッダー・フッター）と主画面を窓に収めて描き、画面切替ボタンで自前の履歴を動かす。
   * Designer の画面・選択・画面タブは変えない。表示確認の一形態で、書込み・外部 Action はない。
   * 仕様: docs/design/graphics/operator-frame.md
   */
  let {
    project,
    startScreenId,
    sectionArrays = readable<SectionArrays>({}),
    onoperatorevent,
    images,
    readings,
    equipmentContext,
    onclose,
    onmessage,
    onopentrend,
    onretiretrend,
    onopenalarms,
    onopenoperations,
    onsilencebuzzer,
    overlay,
    operations,
    tagout,
    live,
  }: {
    project: Project;
    startScreenId: string;
    sectionArrays?: Readable<SectionArrays>;
    onoperatorevent?: (event: OperatorEvent) => void;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    equipmentContext?: EquipmentContext;
    /** 運転表示を閉じる。Runtime の窓（窓いっぱいに出し、閉じない）では渡さない。 */
    onclose?: () => void;
    onmessage: (message: string) => void;
    /** トレンドの配置から履歴の窓を開く（主画面・枠・画面の小窓のどれからでも）。 */
    onopentrend?: (screenId: string, objectId: string, token?: object) => void;
    onretiretrend?: (token: object) => void;
    /** アラーム一覧の窓を開く（バーのボタンと、行き先が「アラーム一覧」の画面切替ボタン）。 */
    onopenalarms?: (locale: DisplayLocale) => void;
    onopenoperations?: () => void;
    /** ブザー停止（警報の host があるときだけ渡す。無ければボタンは押せない）。 */
    onsilencebuzzer?: () => void;
    /** 運転表示の上に重ねる窓（履歴トレンド・アラーム一覧）。運転表示の中に描くので裏の inert を受けない。 */
    overlay?: Snippet;
    /** Runtime の host の運転操作（段階3 §8）。Editor の運転表示では模擬の host（O3c-2）。 */
    operations?: OperationHost;
    /**
     * 札の写し（equipment-tagout §7、#315 T4b）。Runtime は上端の写し（T4a）、
     * Editor の運転表示は模擬の札の写し。工程図の印と画面の上の入力の押せなさに使う。
     */
    tagout?: TagoutDisplay;
    /**
     * トレンドの常時表示（#359 L4c・L5）。主画面・枠（ヘッダー／フッター）・画面の小窓と、
     * それらの埋め込みの画面の中の配置が受ける。
     */
    live?: LiveTrendHost;
  } = $props();

  let previewLocale = $state<DisplayLocale>("ja");
  const locale = $derived(onclose ? previewLocale : appLanguage.locale);
  function changeLanguage(event: Event) {
    const value = (event.currentTarget as HTMLSelectElement).value;
    if (!isDisplayLocale(value)) return;
    if (onclose) previewLocale = value;
    else chooseLocale(value);
  }

  // 開始画面は開いたときに一度だけ決める（以後は履歴が持つ）。
  let history = $state.raw(startHistory(untrack(() => startScreenId)));
  let root = $state<HTMLElement>();
  let stageWidth = $state(0),
    stageHeight = $state(0);
  let popups = $state<{
    showPicker: (origin: HTMLElement, kind?: "screen" | "equipment") => void;
    showEquipment: (
      id: string,
      origin: HTMLElement | SVGElement,
      placement?: OperationPlacement,
    ) => void;
    showPressWrite: (
      request: PressWriteRequest,
      origin: HTMLElement | SVGElement,
    ) => void;
    showTableBatch: (
      placement: TablePlacement,
      actionIndex: number,
      selected: readonly number[],
      origin: HTMLElement | SVGElement,
    ) => void;
  }>();
  // 画面直下の表の選んだ行（#312 W4d）。表示の間だけで保存しない。主画面を替えたら消す。
  let tableSelections = $state<Record<string, number[]>>({});
  function selectTableRows(placement: TablePlacement, rows: number[]) {
    tableSelections = {
      ...tableSelections,
      [tableSelectionKey(placement)]: rows,
    };
  }
  function toggleTableSelection(placement: TablePlacement, row: number) {
    const shape = batchTable(project, placement.screenId, placement.objectId);
    if (!shape) return;
    selectTableRows(
      placement,
      toggleTableRow(
        shape,
        tableSelections[tableSelectionKey(placement)] ?? [],
        row,
      ),
    );
  }
  // 画面の要素から書いた結果の印（#312 W1b）。主画面を替えたら消す。
  // 押したときの世代（pressMarkEpoch）と違う結果は印にしない（遅い応答で古い印を出さない）。
  let pressMarks = $state<Record<string, string>>({});
  let pressMarkEpoch = 0;
  function setPressMark(request: PressWriteRequest, text: string | null) {
    if (request.epoch !== pressMarkEpoch) return;
    const mark = request.mark;
    const { [mark]: _old, ...rest } = pressMarks;
    pressMarks = text === null ? rest : { ...rest, [mark]: text };
  }

  const defaultLocale = $derived(project.localization?.defaultLocale ?? "ja");
  provideDisplayLocale(() => locale);
  provideShapeLanguage((translations) =>
    translations?.[locale] ? locale : defaultLocale,
  );
  const localized = $derived(displayProject(project, locale));
  const displayContext = $derived(
    equipmentContext ? displayEquipment(equipmentContext, locale) : localized,
  );
  const displayScreens = $derived(
    localized.screens.map((screen) => {
      const { label: name } = screenDisplayName(screen, defaultLocale, locale);
      return name !== screen.name ? { ...screen, name } : screen;
    }),
  );
  const find = (id: string | undefined) =>
    id ? displayScreens.find((s) => s.id === id) : undefined;
  const currentId = $derived(currentScreen(history));
  $effect(() => {
    const screenId = currentId;
    onoperatorevent?.({
      type: "screen",
      projectId: project.manifest.projectId,
      screenId,
    });
    untrack(() => {
      pressMarkEpoch++;
      pressMarks = {};
      tableSelections = {};
    });
  });
  const main = $derived(find(currentId));
  const header = $derived(find(project.operatorFrame?.headerScreenId));
  const footer = $derived(find(project.operatorFrame?.footerScreenId));
  const navHistory = $derived({
    canBack: canGoBack(history),
    canForward: canGoForward(history),
  });
  const layout = $derived(
    main
      ? operatorLayout(
          { width: stageWidth, height: stageHeight },
          main,
          header,
          footer,
        )
      : undefined,
  );

  function navigate(target: NavTarget) {
    if (target.kind === "alarmList") onopenalarms?.(locale);
    else if (target.kind === "operationList") onopenoperations?.();
    else if (target.kind === "silenceBuzzer") onsilencebuzzer?.();
    else if (target.kind === "print") void print();
    else if (target.kind === "back") history = goBack(history);
    else if (target.kind === "forward") history = goForward(history);
    else if (target.kind === "screen" && find(target.screenId))
      history = pushScreen(history, target.screenId);
  }
  // 印刷（#314）。押した時点の枠と主画面の写しを A4 横 1 枚で刷る。
  let frame = $state<HTMLElement>();
  let printing = $state(false);
  /** 印刷の窓を開く命令が戻ったのに、刷り終わりの知らせがまだ来ていない。 */
  let printPending = $state(false);
  let discardSheet: (() => void) | undefined;
  async function print() {
    if (printing || !frame || !main || !layout) return;
    printing = true;
    const sheet = createPrintSheet(frame, layout.frame, {
      name: main.name,
      nameLang: screenDisplayName(main, defaultLocale, locale).lang,
      at: new Date(),
      locale,
      imageMissing: m.operator_print_image_missing({}, { locale }),
    });
    discardSheet = sheet.discard;
    try {
      // 印刷の窓を開いている間は画面が止まるので、画像と断りの帯を先に描かせる。
      const complete = await sheet.ready();
      if (sheet.discarded()) return;
      if (!complete) onmessage(m.operator_print_image_missing({}, { locale }));
      const printed = sheet.print();
      printPending = true;
      await printed;
    } catch {
      sheet.discard();
      onmessage(m.operator_print_failed({}, { locale }));
    } finally {
      printing = printPending = false;
    }
  }
  onDestroy(() => discardSheet?.());
  /** 機器の検索を開く（Runtime 上端の「機器一覧」。配置なしなので読むだけ）。 */
  export function showEquipmentPicker(origin: HTMLElement) {
    popups?.showPicker(origin, "equipment");
  }
  function openEquipment(
    id: string,
    origin: SVGElement,
    placement: OperationPlacement,
  ) {
    popups?.showEquipment(id, origin, placement);
  }
  function escape(event: KeyboardEvent) {
    if (
      !onclose ||
      event.key !== "Escape" ||
      event.defaultPrevented ||
      event.isComposing ||
      hasVisibleLayerAbove({ except: root })
    )
      return;
    event.preventDefault();
    onclose();
  }
  // 運転表示の間は Designer の UI を操作できないようにする（Tab で裏へ移らない）。
  onMount(() => {
    const host = root?.parentElement;
    const others = host
      ? [...host.children].filter(
          (element): element is HTMLElement =>
            element !== root &&
            element instanceof HTMLElement &&
            !element.inert &&
            !element.classList.contains("toast-anchor"),
        )
      : [];
    for (const element of others) element.inert = true;
    root?.focus();
    return () => {
      for (const element of others) element.inert = false;
    };
  });
  const place = (box: Box) =>
    `left:${box.x}px;top:${box.y}px;width:${box.width}px;height:${box.height}px`;
</script>

<svelte:window onkeydown={escape} />

{#snippet region(screen: Screen, box: Box, role: "header" | "main" | "footer")}
  <div class="region" data-operator-region={role} style={place(box)}>
    {#key screen.id}
      <Renderer
        {screen}
        symbols={localized.symbols}
        screens={displayScreens}
        trends={project.trends}
        {images}
        {readings}
        equipmentContext={displayContext}
        currentScreenId={currentId}
        {navHistory}
        buzzerAvailable={!!onsilencebuzzer}
        alarmListAvailable={!!onopenalarms}
        {live}
        liveRegion={role}
        embeddedTrendLinks
        onnavigate={navigate}
        onopenequipment={openEquipment}
        onpresswrite={(request, origin) =>
          popups?.showPressWrite({ ...request, epoch: pressMarkEpoch }, origin)}
        {pressMarks}
        {tagout}
        {tableSelections}
        ontableselect={operations?.batch ? toggleTableSelection : undefined}
        ontableaction={operations?.batch
          ? (placement, index, origin) =>
              popups?.showTableBatch(
                placement,
                index,
                tableSelections[tableSelectionKey(placement)] ?? [],
                origin,
              )
          : undefined}
        onopentrend={onopentrend
          ? (objectId, screenId) => onopentrend(screenId ?? screen.id, objectId)
          : undefined}
      />
      {#if screen.conveyor}
        <ConveyorSections
          layout={screen.conveyor}
          arrays={$sectionArrays}
          projectId={project.manifest.projectId}
          screenId={screen.id}
          width={screen.width}
          height={screen.height}
          notify={onoperatorevent}
        />
      {/if}
    {/key}
  </div>
{/snippet}

<div
  class="operator-view"
  class:embedded={!onclose}
  bind:this={root}
  lang={locale}
  role="region"
  aria-label={m.operator_title({}, { locale })}
  tabindex="-1"
  data-operator-screen={currentId}
>
  <div
    class="operator-bar"
    lang={locale}
    role="toolbar"
    aria-label={m.operator_controls({}, { locale })}
  >
    <strong>{m.operator_title({}, { locale })}</strong>
    <span
      lang={main ? screenDisplayName(main, defaultLocale, locale).lang : locale}
      class="current"
      data-testid="operator-current"
      >{main?.name ?? m.operator_missing_name({}, { locale })}</span
    >
    {#if !operations}<span class="note"
        >{m.operator_read_only({}, { locale })}</span
      >{:else if operations.simulated}<span class="note"
        >{m.operator_simulated({}, { locale })}</span
      >{/if}
    {#if printing}<span class="printing" role="status"
        >{printPending
          ? m.operator_print_end_note({}, { locale })
          : m.operator_printing({}, { locale })}</span
      >{/if}
    {#if printPending}<button type="button" onclick={() => discardSheet?.()}
        >{m.operator_print_end({}, { locale })}</button
      >{/if}
    <div class="actions">
      <select
        aria-label={m.language_label({}, { locale })}
        value={locale}
        onchange={changeLanguage}
      >
        <option value="ja" lang="ja">日本語</option>
        <option value="en" lang="en">English</option>
      </select>
      {#if !onclose && languageTarget.available}
        <select
          aria-label={m.language_target_label({}, { locale })}
          title={m.language_target_label({}, { locale })}
          value={languageTarget.personal ? "personal" : "terminal"}
          onchange={(event) =>
            chooseLanguageTarget(event.currentTarget.value === "personal")}
        >
          <option value="terminal"
            >{m.language_target_terminal({}, { locale })}</option
          >
          <option value="personal"
            >{m.language_target_personal({}, { locale })}</option
          >
        </select>
      {/if}
      {#if onopenalarms}<button
          type="button"
          onclick={() => onopenalarms(locale)}
          >{m.operator_alarms({}, { locale })}</button
        >{/if}
      {#if main}<button type="button" disabled={printing} onclick={print}
          >{m.operator_print({}, { locale })}</button
        >{/if}
      <PreviewFullscreen
        scope="operator"
        {locale}
        onactive={() => {}}
        {onmessage}
      />
      {#if onclose}<button type="button" onclick={onclose}
          >{m.operator_exit({}, { locale })}</button
        >{/if}
    </div>
  </div>
  <div
    class="stage"
    lang={defaultLocale}
    bind:clientWidth={stageWidth}
    bind:clientHeight={stageHeight}
  >
    {#if main && layout && layout.scale > 0}
      <div
        class="frame"
        bind:this={frame}
        data-testid="operator-frame"
        style={place(layout.frame)}
      >
        {#if header && layout.header}{@render region(
            header,
            layout.header,
            "header",
          )}{/if}
        {@render region(main, layout.main, "main")}
        {#if footer && layout.footer}{@render region(
            footer,
            layout.footer,
            "footer",
          )}{/if}
      </div>
    {:else if !main}
      <p lang={locale} class="missing" role="status">
        {m.operator_missing({}, { locale })}{onclose
          ? m.operator_missing_exit({}, { locale })
          : ""}
      </p>
    {/if}
    <PreviewPopups
      {locale}
      bind:this={popups}
      onpopup={(type, kind, targetId) =>
        onoperatorevent?.({
          type,
          kind,
          targetId,
          projectId: project.manifest.projectId,
          screenId: currentId,
        })}
      project={localized}
      {images}
      {readings}
      {live}
      equipmentContext={displayContext}
      {onmessage}
      {onopentrend}
      {onretiretrend}
      {operations}
      {tagout}
      onpressresult={setPressMark}
      onbatchselect={selectTableRows}
      pickerNote={m.operator_popup_note({}, { locale })}
    />
  </div>
  {@render overlay?.()}
</div>

<style>
  .operator-view {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: flex;
    flex-direction: column;
    background: #000;
    color: #f8fafc;
    outline: none;
  }
  /* Runtime: fills its container below the top bar instead of the window. */
  .operator-view.embedded {
    position: absolute;
    z-index: auto;
  }
  .operator-bar {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 40px;
    padding: 4px 12px;
    background: #111827;
    border-bottom: 1px solid #1f2937;
    font-size: 14px;
  }
  .operator-bar .current {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }
  .operator-bar .note {
    color: #9ca3af;
    font-size: 12px;
  }
  .operator-bar .printing {
    color: #fde68a;
    font-size: 12px;
  }
  .operator-bar .actions {
    display: flex;
    gap: 8px;
    margin-left: auto;
  }
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
  .frame {
    position: absolute;
  }
  .region {
    position: absolute;
  }
  .missing {
    margin: 2rem;
  }
</style>
