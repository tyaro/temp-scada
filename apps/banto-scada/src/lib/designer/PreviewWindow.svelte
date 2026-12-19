<script lang="ts">
  import { screenDisplayName } from "../screen-localization";
  import type { LiveTrendHost } from "../history/live-trend-state.svelte";
  import EquipmentOperationRows from "./EquipmentOperationRows.svelte";
  import EquipmentFaceplatePanel from "./EquipmentFaceplatePanel.svelte";
  import TuningWindow from "./TuningWindow.svelte";
  import PressWriteEntry from "./PressWriteEntry.svelte";
  import type { PressWriteRequest } from "../press-write";
  import { equipmentFaceplatePanel } from "../faceplate-panel";
  import { operationRows } from "../operation";
  import type {
    OperationHost,
    OperationPlacement,
  } from "../operation-faceplate";
  import SlotReadStatus from "./SlotReadStatus.svelte";
  import type { EquipmentContext } from "../symbol-slots";
  import { onDestroy, untrack } from "svelte";
  import { anchoredPosition, equipmentPopupMaxHeight } from "../preview-popups";
  import { hasVisibleLayerAbove } from "@banto/ui";
  import type { Project, Screen } from "../project";
  import type { TagReadings } from "../tag-presentation";
  import type { PreviewPopup, PopupArea, PopupFrame } from "../preview-popups";
  import ScreenPainting from "../ScreenPainting.svelte";
  import { pressTagView, type TagoutDisplay } from "../tagout-marks";
  let {
    entry,
    locale,
    screen,
    project,
    area,
    rank,
    images,
    readings,
    live,
    equipmentContext,
    onopentrend,
    operations,
    tagout,
    placement = null,
    ondetail,
    writeRequest,
    onpressresult,
    onpresssending,
    onfront,
    onframe,
    onclose,
  }: {
    onopentrend?: (objectId: string) => void;
    entry: PreviewPopup;
    locale: "ja" | "en";
    screen?: Screen;
    project: Project;
    area: PopupArea;
    rank: number;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    /** トレンドの常時表示（#359 L5）。運転表示の画面の小窓だけに渡す。 */
    live?: LiveTrendHost;
    equipmentContext?: EquipmentContext;
    /** Runtime の host の運転操作。あれば機器の小窓に操作の行を出す（段階3 §8）。 */
    operations?: OperationHost;
    /** 札の写し（equipment-tagout §7、#315 T4b）。無ければ札で止めない・印を出さない。 */
    tagout?: TagoutDisplay;
    placement?: OperationPlacement | null;
    /** 機器の小窓の段 9「詳細」でチューニングの窓を開く（#311 F5a）。 */
    ondetail?: (origin: HTMLElement) => void;
    /** 入力の小窓（`write`）の押した要素（#312 W1b）。 */
    writeRequest?: PressWriteRequest;
    /** 入力の小窓から送った結果（`ok` は null）。 */
    onpressresult?: (request: PressWriteRequest, text: string | null) => void;
    /** 入力の小窓の送信中の始まりと終わり（#470 レビュー）。 */
    onpresssending?: (request: PressWriteRequest, busy: boolean) => void;
    onfront: () => void;
    onframe: (frame: PopupFrame) => void;
    onclose: () => void;
  } = $props();
  const equipment = $derived(
    project.equipment?.find(
      (item) => entry.kind !== "screen" && item.id === entry.targetId,
    ),
  );
  const screenTitle = $derived(
    screen &&
      screenDisplayName(
        screen,
        project.localization?.defaultLocale ?? "ja",
        locale,
      ),
  );
  const title = $derived(
    screenTitle?.label ??
      (equipment
        ? `${equipment.code} · ${equipment.nameTranslations?.[locale] ?? equipment.name}`
        : "機器なし"),
  );
  /** 操作の host が無いときの読むだけの盤面（#311 F4b）。 */
  const readOnlyPanel = $derived(
    entry.kind === "equipment" && !operations
      ? equipmentFaceplatePanel(
          entry.targetId,
          equipmentContext ?? project,
          operationRows(project, entry.targetId),
        )
      : undefined,
  );
  let panel = $state<HTMLElement>();
  let drag = $state<{
    pointer: number;
    target: HTMLElement;
    x: number;
    y: number;
    frame: PopupFrame;
    kind: "move" | "resize";
  } | null>(null);
  function release() {
    const previous = drag;
    drag = null;
    if (previous?.target.hasPointerCapture(previous.pointer))
      previous.target.releasePointerCapture(previous.pointer);
    return previous;
  }
  function finish(cancel: boolean) {
    const previous = release();
    if (cancel && previous) onframe(previous.frame);
  }
  export function cancel() {
    finish(true);
  }
  onDestroy(() => {
    release();
  });
  $effect(() => {
    area.width;
    area.height;
    untrack(() => finish(true));
  });
  /**
   * 機器の小窓の高さは盤面の中身に合わせる（空いた下を出さない）。行を開くなど
   * 中身が変われば追従し、利用者が寸法を変えたら以後は合わせない。
   */
  let fitted = true;
  /** 利用者が小窓を動かした（入力の小窓を押した要素の近くへ置き直さない）。 */
  let moved = false;
  $effect(() => {
    void entry.anchor;
    moved = false;
  });
  let headerEl = $state<HTMLElement>();
  let fitEl = $state<HTMLElement>();
  // 入力の小窓（#312 W1b）も中身の高さに合わせる。
  const isEquipment = $derived(
    entry.kind === "equipment" || entry.kind === "write",
  );
  $effect(() => {
    if (!isEquipment || !fitEl || !headerEl) return;
    const header = headerEl,
      content = fitEl;
    // 上限は表示域の高さで決まるので、表示域の高さが変われば合わせ直す。
    const maxHeight = equipmentPopupMaxHeight({ height: area.height });
    // 同じ目標を書き直さない（枠で抑えられて届かない高さを繰り返し求めない）。
    let applied = -1;
    const fit = () =>
      untrack(() => {
        if (!fitted) return;
        const height = Math.ceil(
          header.offsetHeight + content.offsetHeight + 2 /* border */,
        );
        const target = Math.min(maxHeight, height);
        if (target === applied) return;
        applied = target;
        // 入力の小窓は、動かされるまで押した要素の近く（下か上）に置き直す。
        const anchor = moved ? undefined : entry.anchor;
        if (Math.abs(entry.frame.height - target) >= 1)
          onframe({
            ...entry.frame,
            height: target,
            ...(anchor
              ? anchoredPosition(
                  anchor,
                  { width: entry.frame.width, height: target },
                  area,
                )
              : {}),
          });
      });
    // 寸法の反映は次のフレームへ回す（観測の中で寸法を変えるとループの警告になる）。
    let frameId = 0;
    const schedule = () => {
      cancelAnimationFrame(frameId);
      frameId = requestAnimationFrame(fit);
    };
    const observer = new ResizeObserver(schedule);
    observer.observe(content);
    fit();
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frameId);
    };
  });
  function down(event: PointerEvent, kind: "move" | "resize") {
    if (event.button !== 0 || drag) return;
    if (kind === "resize") fitted = false;
    else moved = true;
    event.preventDefault();
    event.stopPropagation();
    onfront();
    const target = event.currentTarget as HTMLElement;
    target.focus({ preventScroll: true });
    drag = {
      pointer: event.pointerId,
      target,
      x: event.clientX,
      y: event.clientY,
      frame: entry.frame,
      kind,
    };
    target.setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (drag?.pointer !== event.pointerId) return;
    const dx = event.clientX - drag.x,
      dy = event.clientY - drag.y;
    onframe(
      drag.kind === "move"
        ? { ...drag.frame, x: drag.frame.x + dx, y: drag.frame.y + dy }
        : {
            ...drag.frame,
            width: drag.frame.width + dx,
            height: drag.frame.height + dy,
          },
    );
  }
  function keys(event: KeyboardEvent, kind: "move" | "resize") {
    if (
      event.isComposing ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      drag
    )
      return;
    const delta = (
      {
        ArrowLeft: [-1, 0],
        ArrowRight: [1, 0],
        ArrowUp: [0, -1],
        ArrowDown: [0, 1],
      } as Record<string, number[]>
    )[event.key];
    if (!delta) return;
    event.preventDefault();
    event.stopPropagation();
    onfront();
    if (kind === "resize") fitted = false;
    else moved = true;
    const step = event.shiftKey ? 32 : 8,
      f = entry.frame;
    onframe(
      kind === "move"
        ? { ...f, x: f.x + delta[0] * step, y: f.y + delta[1] * step }
        : {
            ...f,
            width: f.width + delta[0] * step,
            height: f.height + delta[1] * step,
          },
    );
  }
  function escape(event: KeyboardEvent) {
    if (
      event.key !== "Escape" ||
      event.defaultPrevented ||
      event.isComposing ||
      hasVisibleLayerAbove({ except: panel })
    )
      return;
    if (drag) {
      event.preventDefault();
      finish(true);
      return;
    }
    if (panel?.contains(document.activeElement)) {
      event.preventDefault();
      onclose();
    }
  }
  function focusChanged() {
    if (drag && hasVisibleLayerAbove({ except: panel })) finish(true);
  }
</script>

<svelte:window onkeydown={escape} onblur={() => finish(true)} />
<svelte:document onfocusin={focusChanged} />
<div
  class="preview-window"
  bind:this={panel}
  role="dialog"
  aria-modal="false"
  aria-label={`${
    entry.kind === "equipment"
      ? "機器の小窓"
      : entry.kind === "write"
        ? "書込みの小窓"
        : entry.kind === "tuning"
          ? "チューニングの窓"
          : "画面の小窓"
  }：${title}`}
  data-preview-popup={entry.targetId}
  data-popup-kind={entry.kind}
  tabindex="-1"
  style:left={`${entry.frame.x}px`}
  style:top={`${entry.frame.y}px`}
  style:width={`${entry.frame.width}px`}
  style:height={`${entry.frame.height}px`}
  style:z-index={rank + 1}
  onpointerdowncapture={onfront}
  onfocusin={onfront}
>
  <header bind:this={headerEl}>
    <button
      class="move"
      data-popup-move
      aria-label={`小窓を移動：${title}`}
      title="ドラッグまたは方向キーで移動・Shiftで大きく移動"
      onpointerdown={(e) => down(e, "move")}
      onpointermove={move}
      onpointerup={(e) => {
        move(e);
        finish(false);
      }}
      onpointercancel={() => finish(true)}
      onlostpointercapture={() => finish(true)}
      onkeydown={(e) => keys(e, "move")}
      ><span
        lang={screenTitle?.lang ??
          (equipment?.nameTranslations?.[locale]
            ? locale
            : (project.localization?.defaultLocale ?? "ja"))}>{title}</span
      >{#if entry.kind === "screen"}<small>読取表示の確認</small
        >{:else if entry.kind === "tuning"}<small>チューニング</small
        >{:else if entry.kind === "write"}<small>書込み</small>{/if}</button
    >
    <button
      class="close"
      aria-label={`小窓を閉じる：${title}`}
      title="小窓を閉じる"
      onclick={onclose}>×</button
    >
  </header>
  {#if entry.kind === "equipment"}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scroll region for the faceplate.) -->
    <div
      class="equipment-content"
      tabindex="0"
      role="region"
      aria-label="機器の小窓をスクロール"
    >
      <!-- 盤面（#311 F4b）だけを出す。盤面に出ない slot は F5 の「詳細」で見る。 -->
      <div class="fit" bind:this={fitEl}>
        {#if operations}
          <EquipmentOperationRows
            equipmentId={entry.targetId}
            {project}
            equipmentContext={equipmentContext ?? project}
            host={operations}
            {placement}
          />
        {:else if readOnlyPanel}
          <EquipmentFaceplatePanel panel={readOnlyPanel} />
        {/if}
        <!-- 段 9（instrument-faceplate §1）。すべての機器に出す。 -->
        {#if ondetail}
          <div class="detail">
            <button
              type="button"
              data-equipment-detail
              title="チューニングの窓を開く"
              onclick={(e) => ondetail(e.currentTarget)}>詳細</button
            >
          </div>
        {/if}
      </div>
    </div>
  {:else if entry.kind === "write"}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scroll region for the entry.) -->
    <div
      class="equipment-content"
      tabindex="-1"
      role="region"
      aria-label="書込みの小窓の中身"
    >
      <div class="fit" bind:this={fitEl}>
        {#if operations && writeRequest && placement}
          <!-- 結果は押した要求に結び付ける（送信中に別の要素で押し直されても、前の結果を新しい要素の印にしない）。
               切替スイッチ（W2b）は押すたびに作り直して、押したボタンの確認から始める（送信中の押し直しは
               PreviewPopups が作り直さずに前面へ出すだけ、#470 レビュー）。 -->
          {#each [writeRequest] as request (request.buttonIndex === undefined ? `${request.slotName}|${request.mark}|${request.epoch ?? ""}` : request)}
            <PressWriteEntry
              equipmentId={entry.targetId}
              slotName={request.slotName}
              buttonIndex={request.buttonIndex}
              {project}
              equipmentContext={equipmentContext ?? project}
              host={operations}
              {placement}
              tag={pressTagView(tagout, entry.targetId)}
              {onclose}
              onresult={(text) => onpressresult?.(request, text)}
              onsending={(busy) => onpresssending?.(request, busy)}
            />
          {/each}
        {/if}
      </div>
    </div>
  {:else if entry.kind === "tuning"}
    <TuningWindow
      equipmentId={entry.targetId}
      {project}
      equipmentContext={equipmentContext ?? project}
      {operations}
      {placement}
      {live}
      {onfront}
      {onclose}
    />
  {:else if screen}
    <SlotReadStatus
      {screen}
      screens={project.screens}
      symbols={project.symbols}
      equipmentContext={equipmentContext ?? project}
      compact
    />
    <div class="content">
      <ScreenPainting
        {onopentrend}
        equipmentContext={equipmentContext ?? project}
        {screen}
        screens={project.screens}
        symbols={project.symbols}
        {images}
        {readings}
        {live}
        {tagout}
        trends={project.trends}
      />
    </div>
  {/if}
  <button
    class="resize"
    data-popup-resize
    aria-label={`小窓のサイズを変更：${title}`}
    title="ドラッグまたは方向キーでサイズ変更"
    onpointerdown={(e) => down(e, "resize")}
    onpointermove={move}
    onpointerup={(e) => {
      move(e);
      finish(false);
    }}
    onpointercancel={() => finish(true)}
    onlostpointercapture={() => finish(true)}
    onkeydown={(e) => keys(e, "resize")}>◢</button
  >
</div>

<style>
  .preview-window {
    position: absolute;
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    pointer-events: auto;
    border: 1px solid var(--banto-border);
    border-radius: 5px;
    background: var(--banto-bg);
    color: var(--banto-text);
    box-shadow: 0 5px 20px #0003;
    overflow: hidden;
    min-width: 0;
    min-height: 0;
  }
  .preview-window:focus-within {
    border-color: var(--banto-primary);
  }
  header {
    display: flex;
    flex-shrink: 0;
    min-height: 34px;
    border-bottom: 1px solid var(--banto-border);
    background: var(--banto-surface-subtle);
  }
  button {
    color: inherit;
    background: none;
    border: 0;
    border-radius: 0;
  }
  .move {
    display: block;
    flex: 1;
    min-width: 0;
    text-align: left;
    padding: 6px 9px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: move;
    touch-action: none;
    font-weight: 600;
  }
  small {
    font-size: 10px;
    font-weight: 400;
    margin-left: 10px;
    color: var(--banto-text-muted);
  }
  .close {
    flex: 0 0 34px;
    font-size: 22px;
    cursor: pointer;
  }
  .close:hover {
    background: var(--banto-danger);
    color: white;
  }
  .equipment-content {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  /* 中身の高さを測る枠（右下の寸法の取っ手の分の余白を含む）。 */
  .fit {
    padding-bottom: 18px;
  }
  .detail {
    display: flex;
    justify-content: center;
    padding: 6px 8px 0;
  }
  .detail button {
    min-width: 8em;
    padding: 4px 12px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-surface-subtle);
    cursor: pointer;
  }
  .detail button:hover {
    border-color: var(--banto-primary);
  }
  .content {
    flex: 1;
    min-height: 0;
    overflow: hidden;
    pointer-events: none;
  }
  .resize {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 22px;
    height: 22px;
    padding: 0;
    cursor: nwse-resize;
    touch-action: none;
    color: var(--banto-text-muted);
    background: var(--banto-bg);
    opacity: 0.85;
  }
  button:focus-visible {
    outline: 2px solid var(--banto-primary);
    outline-offset: -3px;
  }
</style>
