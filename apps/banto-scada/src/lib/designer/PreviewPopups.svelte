<script lang="ts">
  import { screenDisplayName } from "../screen-localization";
  import * as m from "../paraglide/messages.js";
  import type { DisplayLocale } from "../localization.svelte";
  import type { LiveTrendHost } from "../history/live-trend-state.svelte";
  import { onDestroy, tick, untrack } from "svelte";
  import { Modal, restoreFocus } from "@banto/ui";
  import type { Project } from "../project";
  import type { TagReadings } from "../tag-presentation";
  import { projectScreenReferences } from "../screen-references";
  import {
    openPopup,
    anchorPopup,
    frontPopup,
    positionPopup,
    constrainPopups,
    closePopup,
    MAX_PREVIEW_POPUPS,
    MAX_POPUP_PLACEMENTS,
    popupKey,
    type PopupKind,
    type PreviewPopups as Windows,
    type PopupFrame,
    type PopupAnchor,
  } from "../preview-popups";
  import {
    pressLatestOnSending,
    pressResultCurrent,
    pressWriteReopen,
    type PressWriteRequest,
  } from "../press-write";
  import PreviewWindow from "./PreviewWindow.svelte";
  import TableBatchDialog from "./TableBatchDialog.svelte";
  import type { TagoutDisplay } from "../tagout-marks";
  import type { TablePlacement } from "../table-batch-run";
  import type { EquipmentContext } from "../symbol-slots";
  import type {
    OperationHost,
    OperationPlacement,
  } from "../operation-faceplate";
  let {
    project,
    equipmentContext,
    images,
    readings,
    live,
    onmessage,
    onopentrend,
    onretiretrend,
    operations,
    tagout,
    onpressresult,
    onbatchselect,
    locale = "ja",
    onpopup,
    pickerNote = "プレビュー専用の読取表示です。位置やサイズは保存せず、画面切替・編集復帰・Project読込で閉じます。",
  }: {
    /** 検索の窓の説明文。既定は Editor の表示プレビュー向け（Runtime は運転表示が渡す）。 */
    onpopup?: (
      type: "popup-open" | "popup-close",
      kind: "equipment" | "screen",
      id: string,
    ) => void;
    pickerNote?: string;
    locale?: DisplayLocale;
    /** 画面の要素から書いた結果（#312 W1b）。`ok` は null、それ以外は印の文。 */
    onpressresult?: (request: PressWriteRequest, text: string | null) => void;
    /** 一括の確認の小窓で全選択・全解除したとき（表の選択を替える、#312 W4d）。 */
    onbatchselect?: (placement: TablePlacement, rows: number[]) => void;
    /** Runtime の host の運転操作（段階3 §8）。Editor では模擬の host（O3c-2）。 */
    operations?: OperationHost;
    /** 札の写し（equipment-tagout §7、#315 T4b）。無ければ札で止めない・印を出さない。 */
    tagout?: TagoutDisplay;
    onopentrend?: (screenId: string, objectId: string, token: object) => void;
    onretiretrend?: (token: object) => void;
    project: Project;
    equipmentContext?: EquipmentContext;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    /** トレンドの常時表示（#359 L5）。運転表示の Popup の画面の配置が受ける。 */
    live?: LiveTrendHost;
    onmessage: (message: string) => void;
  } = $props();
  let root = $state<HTMLElement>(),
    width = $state(0),
    height = $state(0);
  let windows = $state<Windows>([]),
    picker = $state(false),
    pickerKind = $state<PopupKind>("screen"),
    selected = $state(""),
    search = $state("");
  let active = true,
    opener: FocusOrigin | null = null;
  // 図面上の Symbol（SVG）から開いたときも、閉じたら元の Symbol へフォーカスを戻す。
  type FocusOrigin = HTMLElement | SVGElement;
  const origins = new Map<string, FocusOrigin>();
  const trendTokens = new Map<string, object>();
  // 機器の小窓を最後に開いた配置（操作の要求に使う）。一覧から開いたら無し。
  const placements = $state<Record<string, OperationPlacement | undefined>>({});
  // 入力の小窓（#312 W1b）を開いた要素。機器ごとに 1 枚で、押し直すと替わる。
  const writeRequests = $state<Record<string, PressWriteRequest | undefined>>(
    {},
  );
  // 送信中の入力の小窓の要求（小窓ごと）と、印ごとに最後に実行した要求（#470 レビュー）。
  // 世代は実行で送信を始めたときだけ進める（押しただけ・取消・Esc では変えない）。
  const sendingWrites = new Map<string, PressWriteRequest>();
  const latestPress = new Map<string, PressWriteRequest>();
  function pressSending(
    key: string,
    request: PressWriteRequest,
    busy: boolean,
  ) {
    const latest = pressLatestOnSending(
      latestPress.get(request.mark),
      request,
      busy,
    );
    if (latest) latestPress.set(request.mark, latest);
    if (busy) sendingWrites.set(key, request);
    else if (sendingWrites.get(key) === request) sendingWrites.delete(key);
  }
  function pressResult(request: PressWriteRequest, text: string | null) {
    if (pressResultCurrent(latestPress.get(request.mark), request))
      onpressresult?.(request, text);
  }
  const controllers = $state<
    Record<string, { cancel: () => void } | undefined>
  >({});
  $effect(() => {
    const element = root;
    if (!element) return;
    const initial = element.getBoundingClientRect();
    width = initial.width;
    height = initial.height;
    const observer = new ResizeObserver((entries) => {
      const box = entries[0]?.contentRect;
      if (box) {
        width = box.width;
        height = box.height;
      }
    });
    observer.observe(element);
    return () => observer.disconnect();
  });
  const area = $derived({ width, height });
  // Keep DOM nodes stable during pointer capture; fronting changes only z-index.
  const rendered = $derived(
    [...windows].sort((a, b) => popupKey(a).localeCompare(popupKey(b))),
  );
  const costs = $derived(projectScreenReferences(project).expandedCosts);
  const options = $derived(
    (pickerKind === "screen"
      ? project.screens.map((screen) => ({
          id: screen.id,
          ...screenDisplayName(
            screen,
            project.localization?.defaultLocale ?? "ja",
            locale,
          ),
          cost: costs.get(screen.id)!,
        }))
      : (project.equipment ?? []).map((item) => ({
          id: item.id,
          lang: item.nameTranslations?.[locale]
            ? locale
            : (project.localization?.defaultLocale ?? "ja"),
          label: `${item.code} · ${item.nameTranslations?.[locale] ?? item.name}`,
          cost: 0,
        }))
    )
      .map((target) => ({
        ...target,
        existing: windows.some(
          (w) => w.kind === pickerKind && w.targetId === target.id,
        ),
        reason: windows.some(
          (w) => w.kind === pickerKind && w.targetId === target.id,
        )
          ? null
          : windows.length >= MAX_PREVIEW_POPUPS
            ? m.popup_limit({}, { locale })
            : windows.reduce((sum, w) => sum + w.cost, 0) + target.cost >
                MAX_POPUP_PLACEMENTS
              ? m.popup_placements({}, { locale })
              : null,
      }))
      .filter((o) =>
        o.label.toLocaleLowerCase().includes(search.toLocaleLowerCase()),
      ),
  );
  const candidate = $derived(options.find((o) => o.id === selected));
  $effect(() => {
    const missing = windows.filter((w) =>
      w.kind === "screen"
        ? !project.screens.some((s) => s.id === w.targetId)
        : !project.equipment?.some((e) => e.id === w.targetId),
    );
    for (const entry of missing)
      untrack(() => close(entry.targetId, entry.kind));
  });
  $effect(() => {
    const next = area;
    untrack(() => (windows = constrainPopups(windows, next)));
  });
  onDestroy(() => {
    for (const w of windows)
      if (w.kind === "equipment" || w.kind === "screen")
        onpopup?.("popup-close", w.kind, w.targetId);
    active = false;
    for (const token of trendTokens.values()) onretiretrend?.(token);
    trendTokens.clear();
  });
  export function showPicker(origin: HTMLElement, kind: PopupKind = "screen") {
    if (!active) return;
    for (const controller of Object.values(controllers)) controller?.cancel();
    pickerKind = kind;
    opener = origin;
    selected = "";
    search = "";
    picker = true;
  }
  function focusWindow(id: string, kind: PopupKind) {
    void tick().then(() => {
      if (active)
        requestAnimationFrame(() => {
          if (!active) return;
          const panel = root?.querySelector<HTMLElement>(
            `[data-preview-popup="${id}"][data-popup-kind="${kind}"]`,
          );
          // 入力の小窓は入力欄（全選択）か最初のボタンへ。押せなければ見出しへ。
          const initial =
            kind === "write"
              ? panel?.querySelector<HTMLElement>("[data-press-write-initial]")
              : null;
          (
            initial ?? panel?.querySelector<HTMLElement>("[data-popup-move]")
          )?.focus({ preventScroll: true });
          if (initial instanceof HTMLInputElement) initial.select();
        });
    });
  }
  function openTarget(
    id: string,
    kind: PopupKind,
    cost: number,
    anchor?: PopupAnchor,
  ) {
    const key = popupKey({ targetId: id, kind });
    try {
      const existing = windows.some((w) => popupKey(w) === key);
      windows = openPopup(windows, id, cost, area, kind, anchor);
      if (!existing && (kind === "equipment" || kind === "screen"))
        onpopup?.("popup-open", kind, id);
      if (!trendTokens.has(key)) trendTokens.set(key, {});
      if (opener && !origins.has(key)) origins.set(key, opener);
      picker = false;
      focusWindow(id, kind);
    } catch (error) {
      onmessage(error instanceof Error ? error.message : "小窓を開けません。");
    }
  }
  function open() {
    if (!candidate || candidate.reason) return;
    // 一覧から開いた機器の小窓は配置なし（操作できない）。既に配置から開いた
    // 同じ機器の小窓を前面へ出すときも、前の配置を残さない（§8、O3c-1）。
    if (pickerKind === "equipment")
      placements[popupKey({ targetId: candidate.id, kind: "equipment" })] =
        undefined;
    openTarget(candidate.id, pickerKind, candidate.cost);
  }
  export function showEquipment(
    id: string,
    origin: FocusOrigin,
    placement?: OperationPlacement,
  ) {
    if (!active || !project.equipment?.some((item) => item.id === id)) return;
    for (const controller of Object.values(controllers)) controller?.cancel();
    opener = origin;
    placements[popupKey({ targetId: id, kind: "equipment" })] = placement;
    openTarget(id, "equipment", 0);
  }
  /**
   * 画面の `press: "write"` の要素を押したとき（screen-write-entry §5、#312 W1b）。
   * 押した位置の近くに入力の小窓を開く。操作の host が無ければ機器の小窓。
   */
  export function showPressWrite(
    request: PressWriteRequest,
    origin: FocusOrigin,
  ) {
    const id = request.equipmentId;
    if (!active || !project.equipment?.some((item) => item.id === id)) return;
    if (!operations) {
      // 画面直下の表のセル（W3b）は機器の小窓への入口にしない（§4.3）。
      if (!request.placement.cell) showEquipment(id, origin, request.placement);
      return;
    }
    for (const controller of Object.values(controllers)) controller?.cancel();
    const key = popupKey({ targetId: id, kind: "write" });
    // 切替スイッチの送信中に同じスイッチを押し直したら、作り直さず前面へ出すだけ。
    if (
      windows.some((w) => popupKey(w) === key) &&
      pressWriteReopen(writeRequests[key], sendingWrites.get(key), request) ===
        "front"
    ) {
      front(id, "write");
      return;
    }
    const box = origin.getBoundingClientRect(),
      base = root?.getBoundingClientRect();
    const anchor = base
      ? {
          x: box.left - base.left,
          y: box.top - base.top,
          width: box.width,
          height: box.height,
        }
      : undefined;
    const reopened = windows.some((w) => popupKey(w) === key);
    opener = origin;
    origins.delete(key);
    writeRequests[key] = request;
    placements[key] = request.placement;
    openTarget(id, "write", 0, anchor);
    if (reopened && anchor && windows.some((w) => popupKey(w) === key))
      windows = anchorPopup(windows, id, anchor, area);
  }
  /**
   * 機器の小窓の「詳細」からチューニングの窓を開く（instrument-faceplate §3、
   * #311 F5a）。小窓の配置を引き継ぎ、一覧から開いた小窓なら配置なし（読むだけ）。
   * 同じ機器の窓が開いていれば前面へ出す。
   */
  function showTuning(id: string, origin: HTMLElement) {
    if (!active || !project.equipment?.some((item) => item.id === id)) return;
    for (const controller of Object.values(controllers)) controller?.cancel();
    opener = origin;
    placements[popupKey({ targetId: id, kind: "tuning" })] =
      placements[popupKey({ targetId: id, kind: "equipment" })];
    openTarget(id, "tuning", 0);
  }
  function front(id: string, kind: PopupKind) {
    if (active) windows = frontPopup(windows, id, kind);
  }
  function frame(id: string, kind: PopupKind, value: PopupFrame) {
    if (active && windows.some((w) => w.targetId === id && w.kind === kind))
      windows = positionPopup(windows, id, value, area, kind);
  }
  function close(id: string, kind: PopupKind) {
    const panel = root?.querySelector<HTMLElement>(
        `[data-preview-popup="${id}"][data-popup-kind="${kind}"]`,
      ),
      restore = !!panel?.contains(document.activeElement),
      origin = origins.get(popupKey({ targetId: id, kind }));
    const key = popupKey({ targetId: id, kind });
    const token = trendTokens.get(key);
    if (token) onretiretrend?.(token);
    trendTokens.delete(key);
    if (
      (kind === "equipment" || kind === "screen") &&
      windows.some((w) => popupKey(w) === key)
    )
      onpopup?.("popup-close", kind, id);
    windows = closePopup(windows, id, kind);
    delete placements[key];
    delete writeRequests[key];
    sendingWrites.delete(key);
    origins.delete(popupKey({ targetId: id, kind }));
    if (restore)
      void tick().then(() => {
        if (active)
          restoreFocus(
            origin as HTMLElement | undefined,
            () => opener as HTMLElement | null,
          );
      });
  }
  // 選んで一括の確認の小窓（#312 W4d）。画面に 1 つ。
  let batch = $state<{
    placement: TablePlacement;
    actionIndex: number;
    selected: number[];
    origin: FocusOrigin;
  } | null>(null);
  /**
   * 画面直下の表の一括のボタンを押したとき（screen-write-entry §6）。開いている
   * 小窓の操作は取り消し、確認の小窓を開く。一括の host が無ければ何もしない。
   */
  export function showTableBatch(
    placement: TablePlacement,
    actionIndex: number,
    selected: readonly number[],
    origin: FocusOrigin,
  ) {
    if (!active || !operations?.batch || batch) return;
    for (const controller of Object.values(controllers)) controller?.cancel();
    batch = { placement, actionIndex, selected: [...selected], origin };
  }
</script>

<div class="popup-area" bind:this={root} role="group" aria-label="小窓表示領域">
  {#each rendered as entry (popupKey(entry))}
    {@const screen =
      entry.kind === "screen"
        ? project.screens.find((s) => s.id === entry.targetId)
        : undefined}
    <PreviewWindow
      onopentrend={entry.kind === "screen"
        ? (objectId) => {
            const token = trendTokens.get(popupKey(entry));
            if (
              active &&
              token &&
              windows.some((w) => popupKey(w) === popupKey(entry))
            )
              onopentrend?.(entry.targetId, objectId, token);
          }
        : undefined}
      bind:this={controllers[popupKey(entry)]}
      {entry}
      {locale}
      {screen}
      {project}
      {area}
      {equipmentContext}
      {operations}
      {tagout}
      placement={placements[popupKey(entry)] ?? null}
      writeRequest={entry.kind === "write"
        ? writeRequests[popupKey(entry)]
        : undefined}
      onpressresult={pressResult}
      onpresssending={(request, busy) =>
        pressSending(popupKey(entry), request, busy)}
      ondetail={entry.kind === "equipment"
        ? (origin) => showTuning(entry.targetId, origin)
        : undefined}
      rank={windows.findIndex((w) => popupKey(w) === popupKey(entry))}
      {images}
      {readings}
      live={entry.kind === "screen" || entry.kind === "tuning"
        ? live
        : undefined}
      onfront={() => front(entry.targetId, entry.kind)}
      onframe={(value) => frame(entry.targetId, entry.kind, value)}
      onclose={() => close(entry.targetId, entry.kind)}
    />
  {/each}
</div>
{#if batch && operations}
  {@const current = batch}
  <TableBatchDialog
    {project}
    host={operations}
    {tagout}
    placement={current.placement}
    actionIndex={current.actionIndex}
    selected={current.selected}
    onselect={(rows) => {
      if (batch) batch.selected = rows;
      onbatchselect?.(current.placement, rows);
    }}
    onclose={() => (batch = null)}
    focusFallback={() =>
      current.origin.isConnected ? (current.origin as HTMLElement) : null}
  />
{/if}
<div lang={locale}>
  <Modal
    messages={{ overlayClose: () => m.ui_overlay_close({}, { locale }) }}
    open={picker}
    title={pickerKind === "screen"
      ? m.popup_screen_title({}, { locale })
      : m.runtime_equipment_list({}, { locale })}
    onclose={() => (picker = false)}
    focusFallback={() => opener as HTMLElement | null}
  >
    <p data-picker-note lang={locale}>{pickerNote}</p>
    <label class="banto-field banto-field--stacked"
      ><span class="banto-field-label"
        >{pickerKind === "screen"
          ? m.popup_screen_search({}, { locale })
          : m.popup_equipment_search({}, { locale })}</span
      ><input
        class="banto-field-control"
        type="search"
        aria-label={pickerKind === "screen"
          ? m.popup_screen_search_label({}, { locale })
          : m.popup_equipment_search_label({}, { locale })}
        bind:value={search}
      /></label
    >
    <div
      class="sources"
      role="group"
      aria-label={pickerKind === "screen"
        ? m.popup_screens({}, { locale })
        : m.popup_equipment({}, { locale })}
    >
      {#each options as option (option.id)}
        <label
          ><input
            type="radio"
            name="popup-source"
            value={option.id}
            bind:group={selected}
            disabled={!!option.reason}
          /><span
            ><span lang={option.lang}>{option.label}</span
            >{#if option.existing}<small
                >{m.popup_existing({}, { locale })}</small
              >{/if}{#if option.reason}<small>{option.reason}</small>{/if}</span
          ></label
        >
      {/each}
      {#if !options.length}<p>
          {pickerKind === "screen"
            ? m.popup_no_screens({}, { locale })
            : m.popup_no_equipment({}, { locale })}
        </p>{/if}
    </div>
    <div class="actions">
      <button onclick={() => (picker = false)}
        >{m.popup_cancel({}, { locale })}</button
      ><button disabled={!candidate || !!candidate.reason} onclick={open}
        >{m.popup_open({}, { locale })}</button
      >
    </div>
  </Modal>
</div>

<style>
  .popup-area {
    position: absolute;
    inset: 0;
    pointer-events: none;
    overflow: hidden;
  }
  .sources {
    max-height: 40vh;
    overflow: auto;
    margin: 1rem 0;
  }
  .sources label {
    display: flex;
    gap: 0.6rem;
    padding: 0.5rem 0;
    align-items: start;
  }
  .sources input {
    margin-top: 0.3rem;
  }
  small {
    display: block;
    color: var(--banto-text-muted);
    font-size: 0.8rem;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
  input[type="search"] {
    width: 100%;
  }
</style>
