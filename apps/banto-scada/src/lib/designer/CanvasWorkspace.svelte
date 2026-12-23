<script lang="ts" module>
  export type CanvasContext = {
    objectId: string | null;
    origin: HTMLElement;
    point: { x: number; y: number };
    designPoint: { x: number; y: number } | null;
  };
  export type CanvasView = {
    hand: boolean;
    zoom: number | null;
    scale: number;
    fit: number;
    bounds: { x: number; y: number; width: number; height: number };
  };
</script>

<script lang="ts">
  import type { TrendDefinition } from "../trend-definitions";
  import type { TagReadings } from "../tag-presentation";
  import type { EquipmentContext } from "../symbol-slots";
  import type { PressWriteRequest } from "../press-write";
  import type { TablePlacement } from "../table-batch-run";
  import { tick, untrack, flushSync } from "svelte";
  import { selectionTarget, selectionView } from "../selection-view";
  import { wheelPixels, wheelZoom } from "../wheel-navigation";
  import Renderer from "../Renderer.svelte";
  import Ruler from "./Ruler.svelte";
  import type { NavTarget, Screen, SymbolDefinition, Point } from "../project";
  import type { ConnectionEnd, EndpointConnection } from "../connections";
  import type { Geometry } from "../resize";
  import { objectsInRange, selectionBox } from "../range-selection";
  import { snapCoordinate } from "../snap";
  import { PALETTE_MIME } from "./palette-drag";
  import { CONNECTION_SNAP_PX, centeredSnap } from "../connection-snap";
  import {
    clickDraft,
    draftPointer,
    emptyDraft,
    finishDraft,
    removeLastVertex,
    LINE_DRAW_STROKE,
    type DrawPointer,
    type FinishedLine,
    type LineDraft,
    type LineDrawKind,
  } from "../line-drawing";
  import {
    fitZoom,
    viewLayout,
    viewFromCenter,
    zoomAt,
    zoomLevels,
    type ViewState,
  } from "../viewport";
  import type { TagoutDisplay } from "../tagout-marks";
  let {
    screen,
    symbols,
    trends = [],
    onopentrend,
    onopenequipment,
    onpresswrite,
    pressMarks,
    tagout,
    tableSelections,
    ontableselect,
    ontableaction,
    onnavigate,
    buzzerAvailable = false,
    screens = [],
    currentScreenId,
    equipmentContext,
    readings,
    images,
    editable,
    selectedIds,
    showGrid,
    showRulers,
    snapEnabled,
    gridSize,
    onbeforeedit,
    onselect,
    onrangeselect,
    onnudge,
    onmove,
    onresize,
    onvertexmove,
    onvertexconnect,
    canDropPart,
    ondropPart,
    onviewchange,
    oncontextrequest,
    placing,
    placeReady,
    onplacepoint,
    oncancelplacement,
    drawLine = null,
    ondrawline,
  }: {
    screen: Screen | SymbolDefinition;
    symbols: SymbolDefinition[];
    trends?: readonly TrendDefinition[];
    onopentrend?: (objectId: string) => void;
    onopenequipment?: (
      equipmentId: string,
      origin: SVGElement,
      placement: { screenId: string; objectId: string },
    ) => void;
    /** 表示プレビューで `press: "write"` の要素を押したとき（#312 W1b）。編集中は渡さない。 */
    onpresswrite?: (request: PressWriteRequest, origin: SVGElement) => void;
    /** 画面の要素から書いた最後の結果の印（#312 W1b）。 */
    pressMarks?: Readonly<Record<string, string>>;
    /** 札の写し（#315 T4b）。表示プレビューだけで渡す（編集中は Renderer が使わない）。 */
    tagout?: TagoutDisplay;
    /** 画面直下の表の選んだ行と、チェック・一括のボタンの押下（#312 W4d）。 */
    tableSelections?: Readonly<Record<string, readonly number[]>>;
    ontableselect?: (placement: TablePlacement, row: number) => void;
    ontableaction?: (
      placement: TablePlacement,
      actionIndex: number,
      origin: SVGElement,
    ) => void;
    /** 表示プレビューで画面切替ボタンを押したとき。編集中は渡さない。 */
    onnavigate?: (target: NavTarget) => void;
    /** ブザー停止を送れる（警報の host がある）。 */
    buzzerAvailable?: boolean;
    screens?: Screen[];
    /** 画面切替ボタンが「表示中の画面」とみなす id（ひな形の行のページ）。 */
    currentScreenId?: string;
    equipmentContext?: EquipmentContext;
    readings?: TagReadings;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    editable: boolean;
    selectedIds: string[];
    showGrid: boolean;
    showRulers: boolean;
    snapEnabled: boolean;
    gridSize: number;
    onbeforeedit?: () => boolean;
    onselect: (
      id: string | null,
      additive: boolean,
      preserve: boolean,
    ) => string[];
    onrangeselect: (ids: string[], additive: boolean) => void;
    onnudge: (direction: Point, large: boolean) => void;
    onmove: (ids: string[], dx: number, dy: number) => void;
    onresize: (id: string, geometry: Geometry) => void;
    onvertexmove: (id: string, index: number, point: Point) => void;
    onvertexconnect: (
      id: string,
      endpoint: ConnectionEnd,
      connection: EndpointConnection,
    ) => void;
    canDropPart: () => boolean;
    ondropPart: (token: string, center: Point) => void;
    onviewchange: (view: CanvasView) => void;
    oncontextrequest: (request: CanvasContext) => void;
    placing: boolean;
    placeReady: boolean;
    onplacepoint: (center: Point) => void;
    oncancelplacement: () => void;
    /**
     * 「位置を指定して配置」で選んだ線・配管（#306 E4）。クリックで頂点を足して描き、
     * 始点・終点を anchor へ吸着させる。null なら今どおり既定の形を置く。
     */
    drawLine?: LineDrawKind | null;
    ondrawline?: (line: FinishedLine) => void;
  } = $props();
  let viewport = $state<HTMLDivElement>();
  let renderer = $state<{
    cancelInteraction(): void;
    isInteracting(): boolean;
  }>();
  let dropPoint = $state<Point | null>(null);
  let placementPoint = $state<Point | null>(null);
  let placementDown: {
    pointer: number;
    x: number;
    y: number;
    point: Point | null;
  } | null = null;
  function cancelPlacementPointer() {
    const previous = placementDown;
    placementDown = null;
    placementPoint = null;
    if (previous && viewport?.hasPointerCapture(previous.pointer))
      viewport.releasePointerCapture(previous.pointer);
  }
  $effect(() => {
    if (!placing || !editable) untrack(cancelPlacementPointer);
  });
  /** 作図中の線（#306 E4）と、ポインタの位置に置く次の点。 */
  let lineDraft = $state.raw<LineDraft | null>(null);
  let drawHover = $state.raw<ReturnType<typeof draftPointer> | null>(null);
  const drawing = $derived(editable && placing && !!drawLine && !!ondrawline);
  $effect(() => {
    // 画面・モード・配置・種類が変わったら作図中の頂点を捨てる。
    screen.id;
    drawing;
    drawLine;
    untrack(clearDraft);
  });
  function clearDraft() {
    lineDraft = null;
    drawHover = null;
  }
  function drawInput(event: {
    clientX: number;
    clientY: number;
    altKey: boolean;
    shiftKey: boolean;
  }): DrawPointer | null {
    // 画面の外（余白）にも頂点を置ける。表示とクリックは同じ点を使う（#373 のレビュー、
    // 画面外にとりあえず置く使い方をオーナーが許容した）。
    const matrix = viewport
      ?.querySelector<SVGSVGElement>(".sheet > svg")
      ?.getScreenCTM();
    if (!matrix) return null;
    let raw: Point;
    try {
      const p = new DOMPoint(event.clientX, event.clientY).matrixTransform(
        matrix.inverse(),
      );
      raw = { x: p.x, y: p.y };
    } catch {
      return null;
    }
    if (!Number.isFinite(raw.x) || !Number.isFinite(raw.y)) return null;
    const grid =
      snapEnabled && !event.altKey
        ? {
            x: snapCoordinate(raw.x, gridSize),
            y: snapCoordinate(raw.y, gridSize),
          }
        : raw;
    return {
      grid,
      raw,
      shift: event.shiftKey,
      noSnap: event.altKey,
      radius: CONNECTION_SNAP_PX / scale,
      repeatRadius: 5 / scale,
    };
  }
  const drawTargets = $derived("background" in screen ? screen.objects : null);
  function hoverDraw(event: PointerEvent) {
    const input = drawInput(event);
    drawHover =
      input && drawLine
        ? draftPointer(lineDraft ?? emptyDraft(drawLine), drawTargets, input)
        : null;
  }
  function clickDraw(event: PointerEvent) {
    const input = drawInput(event);
    if (!input || !drawLine || !ondrawline) return;
    const step = clickDraft(
      lineDraft ?? emptyDraft(drawLine),
      drawTargets,
      input,
    );
    lineDraft = step.draft.points.length ? step.draft : null;
    drawHover = null;
    if (step.finished) ondrawline(step.finished);
  }
  /** 作図中の線の表示（確定した頂点＋ポインタの点）。 */
  const draftPoints = $derived.by(() => {
    if (!drawing) return null;
    const points = [...(lineDraft?.points ?? [])];
    if (drawHover) points.push(drawHover.point);
    return points.length ? points : null;
  });
  let range = $state<{
    pointer: number;
    start: Point;
    current: Point;
    client: Point;
    additive: boolean;
    active: boolean;
  } | null>(null);
  const rangeBox = $derived(
    range?.active ? selectionBox(range.start, range.current) : null,
  );
  function cancelRange() {
    const previous = range;
    range = null;
    if (previous && viewport?.hasPointerCapture(previous.pointer))
      viewport.releasePointerCapture(previous.pointer);
  }
  $effect(() => {
    // A range belongs to one model snapshot and interaction mode.
    screen;
    editable;
    placing;
    hand;
    space;
    untrack(cancelRange);
  });
  function canvasPoint(
    event: { clientX: number; clientY: number },
    clamp = false,
  ): Point | null {
    const matrix = viewport
      ?.querySelector<SVGSVGElement>(".sheet > svg")
      ?.getScreenCTM();
    if (!matrix) return null;
    try {
      const point = new DOMPoint(event.clientX, event.clientY).matrixTransform(
        matrix.inverse(),
      );
      if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) return null;
      if (clamp)
        return {
          x: Math.max(0, Math.min(screen.width, point.x)),
          y: Math.max(0, Math.min(screen.height, point.y)),
        };
      if (
        point.x < 0 ||
        point.y < 0 ||
        point.x > screen.width ||
        point.y > screen.height
      )
        return null;
      return { x: point.x, y: point.y };
    } catch {
      return null;
    }
  }
  function palettePoint(event: {
    clientX: number;
    clientY: number;
    altKey: boolean;
  }): Point | null {
    const point = canvasPoint(event);
    if (!point) return null;
    return snapEnabled && !event.altKey
      ? {
          x: Math.min(
            screen.width,
            Math.max(0, snapCoordinate(point.x, gridSize)),
          ),
          y: Math.min(
            screen.height,
            Math.max(0, snapCoordinate(point.y, gridSize)),
          ),
        }
      : point;
  }
  function dragOver(event: DragEvent) {
    if (
      !editable ||
      !canDropPart() ||
      !event.dataTransfer?.types.includes(PALETTE_MIME)
    )
      return;
    event.preventDefault();
    dropPoint = palettePoint(event);
    event.dataTransfer.dropEffect = dropPoint ? "copy" : "none";
  }
  function dropPart(event: DragEvent) {
    dropPoint = null;
    if (
      !editable ||
      !canDropPart() ||
      !event.dataTransfer?.types.includes(PALETTE_MIME)
    )
      return;
    event.preventDefault();
    const center = palettePoint(event);
    if (center) ondropPart(event.dataTransfer.getData(PALETTE_MIME), center);
  }
  /**
   * The viewport's inner area without borders and scrollbars, rounded down.
   * clientWidth/clientHeight round to the nearest pixel, so a 751.5px area
   * reports 752; a world sized from that overflows by half a pixel, shows a
   * scrollbar, shrinks the area and refits, and the scrollbar keeps flickering.
   */
  function innerSize(element: HTMLElement) {
    const box = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    const borderX =
      parseFloat(style.borderLeftWidth) + parseFloat(style.borderRightWidth);
    const borderY =
      parseFloat(style.borderTopWidth) + parseFloat(style.borderBottomWidth);
    const scrollbarX = Math.max(
      0,
      element.offsetWidth - element.clientWidth - borderX,
    );
    const scrollbarY = Math.max(
      0,
      element.offsetHeight - element.clientHeight - borderY,
    );
    return {
      width: Math.min(
        element.clientWidth,
        Math.floor(box.width - borderX - scrollbarX),
      ),
      height: Math.min(
        element.clientHeight,
        Math.floor(box.height - borderY - scrollbarY),
      ),
    };
  }
  let size = $state({ width: 800, height: 500 });
  let views = $state<Record<string, ViewState>>({});
  let centerRooms = $state<Record<string, boolean>>({});
  let resizeAnchor: { id: string; center: Point } | null = null;
  let hand = $state(false),
    space = $state(false);
  let pan = $state<{
    pointer: number;
    id: string;
    start: Point;
    scroll: Point;
  } | null>(null);
  const stored = $derived(views[screen.id]);
  const fit = $derived(fitZoom(screen, size));
  const scale = $derived(editable && stored?.zoom != null ? stored.zoom : fit);
  const centerRoom = $derived(
    editable && stored?.zoom != null && !!centerRooms[screen.id],
  );
  const layout = $derived(viewLayout(screen, size, scale, centerRoom));
  function restoreCenter(center: Point) {
    if (!viewport) return;
    const state = viewFromCenter(screen, size, scale, center, centerRoom);
    viewport.scrollLeft = state.left;
    viewport.scrollTop = state.top;
    views[screen.id] = state;
  }
  export function cancelInteractions() {
    renderer?.cancelInteraction();
    cancelRange();
    cancelPlacementPointer();
    cancelPan();
    space = false;
    dropPoint = null;
  }
  export function preparePanelResize(continuous = false) {
    if (!editable || stored?.zoom == null) return;
    const anchor = {
      id: screen.id,
      center:
        resizeAnchor?.id === screen.id ? resizeAnchor.center : visibleCenter(),
    };
    resizeAnchor = anchor;
    centerRooms[screen.id] = true;
    if (!continuous) finishPanelResize();
  }
  export function finishPanelResize() {
    const anchor = resizeAnchor;
    if (!anchor) return;
    // ResizeObserver and layout restoration settle before the final center is committed.
    void tick().then(() =>
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          if (resizeAnchor !== anchor || screen.id !== anchor.id || !editable)
            return;
          restoreCenter(anchor.center);
          resizeAnchor = null;
        }),
      ),
    );
  }
  export function setHand(value: boolean) {
    hand = value;
  }
  $effect(() => {
    const view = {
      hand,
      zoom: editable ? (stored?.zoom ?? null) : null,
      scale,
      fit,
      bounds: {
        x: ((stored?.left ?? 0) - layout.x) / scale,
        y: ((stored?.top ?? 0) - layout.y) / scale,
        width: size.width / scale,
        height: size.height / scale,
      },
    };
    untrack(() => onviewchange(view));
  });
  const panning = $derived(editable && (hand || space || !!pan));
  const marker = $derived(
    dropPoint ??
      (placing && placeReady && !panning && !drawing ? placementPoint : null),
  );
  $effect(() => {
    const element = viewport;
    if (!element) return;
    const update = () => {
      const measured = innerSize(element);
      if (measured.width && measured.height) size = measured;
    };
    const observer = new ResizeObserver(update);
    observer.observe(element);
    update();
    return () => observer.disconnect();
  });
  $effect(() => {
    const element = viewport,
      id = screen.id,
      editing = editable;
    // scale と領域サイズの変更時だけ復元し、通常のスクロールを巻き戻さない。
    scale;
    size.width;
    size.height;
    layout.x;
    layout.y;
    const state = untrack(() => views[id]);
    if (resizeAnchor && (resizeAnchor.id !== id || !editing))
      resizeAnchor = null;
    const anchor = resizeAnchor;
    pan = null;
    space = false;
    dropPoint = null;
    untrack(cancelPlacementPointer);
    untrack(cancelRange);
    if (!element) return;
    void tick().then(() => {
      if (screen.id !== id || editable !== editing || viewport !== element)
        return;
      if (resizeAnchor && resizeAnchor === anchor) {
        restoreCenter(resizeAnchor.center);
        return;
      }
      element.scrollLeft = editing && state?.zoom != null ? state.left : 0;
      element.scrollTop = editing && state?.zoom != null ? state.top : 0;
    });
  });
  export function centerOn(center: Point) {
    if (!editable || !viewport || stored?.zoom == null) return;
    cancelPlacementPointer();
    cancelRange();
    resizeAnchor = null;
    restoreCenter(center);
  }
  export function visibleCenter(): Point {
    return {
      x: ((viewport?.scrollLeft ?? 0) + size.width / 2 - layout.x) / scale,
      y: ((viewport?.scrollTop ?? 0) + size.height / 2 - layout.y) / scale,
    };
  }
  function remember() {
    if (!viewport || !editable || resizeAnchor) return;
    views[screen.id] = {
      zoom: stored?.zoom ?? null,
      left: viewport.scrollLeft,
      top: viewport.scrollTop,
    };
  }
  export function showSelection() {
    if (
      !viewport ||
      !editable ||
      placing ||
      pan ||
      range ||
      placementDown ||
      space ||
      renderer?.isInteracting()
    )
      return false;
    const target = selectionTarget(screen, selectedIds);
    if (!target.bounds) return false;
    let measured = innerSize(viewport);
    let state = selectionView(screen, measured, target.bounds);
    resizeAnchor = null;
    dropPoint = null;
    flushSync(() => {
      size = measured;
      centerRooms[screen.id] = true;
      views[screen.id] = state;
    });
    // Center-room margins can introduce scrollbars. Settle once using their real client area.
    const settled = innerSize(viewport);
    if (
      settled.width !== measured.width ||
      settled.height !== measured.height
    ) {
      measured = settled;
      state = selectionView(screen, measured, target.bounds);
      flushSync(() => {
        size = measured;
        views[screen.id] = state;
      });
    }
    viewport.scrollLeft = state.left;
    viewport.scrollTop = state.top;
    remember();
    return true;
  }
  export function zoom(value: number | null) {
    if (!viewport || !editable) return;
    resizeAnchor = null;
    if (value === null) {
      views[screen.id] = { zoom: null, left: 0, top: 0 };
      return;
    }
    views[screen.id] = zoomAt(
      screen,
      size,
      scale,
      Math.max(0.25, Math.min(4, value)),
      { x: viewport.scrollLeft, y: viewport.scrollTop },
      { x: size.width / 2, y: size.height / 2 },
      { before: centerRoom, after: !!centerRooms[screen.id] },
    );
  }
  function wheel(event: WheelEvent) {
    if (!viewport || event.altKey || event.metaKey) return;
    const zooming = editable && event.ctrlKey;
    // Preview retains its existing fit view and the browser's Ctrl-wheel behavior.
    if (event.ctrlKey && !zooming) return;
    renderer?.cancelInteraction();
    cancelRange();
    cancelPlacementPointer();
    if (pan) cancelPan();
    dropPoint = null;
    if (zooming) {
      event.preventDefault();
      const delta = wheelPixels(event.deltaY, event.deltaMode, size.height);
      if (!delta) return;
      const next = wheelZoom(scale, delta);
      if (Math.abs(next - scale) < 0.000001) return;
      resizeAnchor = null;
      const box = viewport.getBoundingClientRect();
      const state = zoomAt(
        screen,
        size,
        scale,
        next,
        { x: viewport.scrollLeft, y: viewport.scrollTop },
        {
          x: event.clientX - box.left - viewport.clientLeft,
          y: event.clientY - box.top - viewport.clientTop,
        },
        { before: centerRoom, after: true },
      );
      flushSync(() => {
        centerRooms[screen.id] = true;
        views[screen.id] = state;
      });
      viewport.scrollLeft = state.left;
      viewport.scrollTop = state.top;
      remember();
    } else if (event.shiftKey) {
      event.preventDefault();
      viewport.scrollLeft += wheelPixels(
        event.deltaY || event.deltaX,
        event.deltaMode,
        size.width,
      );
      remember();
    }
    // Plain wheel and trackpad horizontal deltas retain native scrolling.
  }
  $effect(() => {
    const element = viewport;
    if (!element) return;
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  });
  export function revealObject(id: string) {
    if (!viewport || !editable) return;
    const target = [
      ...viewport.querySelectorAll<SVGElement>("[data-object-id]"),
    ].find((element) => element.dataset.objectId === id);
    if (!target) return;
    const bounds = target.getBoundingClientRect();
    const box = viewport.getBoundingClientRect();
    const left = box.left + viewport.clientLeft,
      top = box.top + viewport.clientTop;
    const shift = (
      start: number,
      end: number,
      origin: number,
      extent: number,
    ) =>
      end - start > extent
        ? start - origin
        : start < origin
          ? start - origin
          : end > origin + extent
            ? end - origin - extent
            : 0;
    viewport.scrollLeft += shift(
      bounds.left,
      bounds.right,
      left + 12,
      Math.max(1, viewport.clientWidth - 24),
    );
    viewport.scrollTop += shift(
      bounds.top,
      bounds.bottom,
      top + 12,
      Math.max(1, viewport.clientHeight - 24),
    );
    remember();
    viewport.focus({ preventScroll: true });
  }
  export function stepZoom(direction: number) {
    const next =
      direction > 0
        ? zoomLevels.find((v) => v > scale + 0.001)
        : [...zoomLevels].reverse().find((v) => v < scale - 0.001);
    zoom(next ?? (direction > 0 ? 4 : 0.25));
  }
  function key(event: KeyboardEvent) {
    if (range && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancelRange();
      return;
    }
    if (
      range &&
      (event.code === "Space" ||
        event.ctrlKey ||
        event.metaKey ||
        event.key.startsWith("Arrow") ||
        event.key === "Delete" ||
        event.key === "Backspace")
    )
      cancelRange();
    if (event.key === "Escape" && pan) {
      event.preventDefault();
      event.stopPropagation();
      cancelPan();
      return;
    }
    if (
      !editable ||
      event.isComposing ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      (event.target instanceof Element &&
        event.target.closest("input,textarea,select,[contenteditable]"))
    )
      return;
    if (placing && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      // 作図中なら作図だけを取り消し、配置の状態は残す（#306 E4）。
      if (drawing && lineDraft) clearDraft();
      else oncancelplacement();
      return;
    }
    if (drawing && lineDraft && event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      const finished = finishDraft(lineDraft);
      if (finished && ondrawline) {
        clearDraft();
        ondrawline(finished);
      }
      return;
    }
    if (drawing && lineDraft && event.key === "Backspace") {
      event.preventDefault();
      event.stopPropagation();
      const next = removeLastVertex(lineDraft);
      lineDraft = next.points.length ? next : null;
      drawHover = null;
      return;
    }
    if (placing && event.key === "Enter" && event.target === viewport) {
      event.preventDefault();
      event.stopPropagation();
      const center = visibleCenter();
      if (
        !placeReady ||
        center.x < 0 ||
        center.y < 0 ||
        center.x > screen.width ||
        center.y > screen.height
      )
        return;
      onplacepoint(
        snapEnabled
          ? {
              x: Math.max(
                0,
                Math.min(screen.width, snapCoordinate(center.x, gridSize)),
              ),
              y: Math.max(
                0,
                Math.min(screen.height, snapCoordinate(center.y, gridSize)),
              ),
            }
          : center,
      );
      return;
    }
    if (
      placing &&
      (event.key.startsWith("Arrow") ||
        event.key === "Delete" ||
        event.key === "Backspace")
    ) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    const direction = {
      ArrowLeft: { x: -1, y: 0 },
      ArrowRight: { x: 1, y: 0 },
      ArrowUp: { x: 0, y: -1 },
      ArrowDown: { x: 0, y: 1 },
    }[event.key];
    if (
      direction &&
      event.target === viewport &&
      selectedIds.length &&
      !panning
    ) {
      event.preventDefault();
      event.stopPropagation();
      renderer?.cancelInteraction();
      onnudge(direction, event.shiftKey);
      return;
    }
    if (
      event.key === "ContextMenu" ||
      (event.shiftKey && event.key === "F10")
    ) {
      event.preventDefault();
      keyContextUntil = performance.now() + KEY_CONTEXT_ECHO_MS;
      requestContext();
      return;
    }
    if (event.code === "Space") {
      event.preventDefault();
      event.stopPropagation();
      space = true;
    }
  }
  // Windows の Chromium（WebView2 を含む）は、ContextMenu キーを離したときにも
  // contextmenu を出し、keydown の preventDefault では止まらない。キーで開いた
  // 直後の右ボタン以外の contextmenu はそのこだまとして捨てる。対象が viewport
  // なので、選択中の配置の操作を空白の操作で上書きしてしまうため。
  const KEY_CONTEXT_ECHO_MS = 1000;
  let keyContextUntil = 0;
  function requestContext(event?: MouseEvent) {
    if (!editable || !viewport) return;
    event?.preventDefault();
    if (event && event.button !== 2 && performance.now() < keyContextUntil) {
      keyContextUntil = 0;
      return;
    }
    if (range) {
      cancelRange();
      return;
    }
    if (placing) {
      cancelPlacementPointer();
      if (drawing && lineDraft) clearDraft();
      else oncancelplacement();
      return;
    }
    const rect = viewport.getBoundingClientRect();
    const point = event
      ? { x: event.clientX, y: event.clientY }
      : {
          x: rect.left + viewport.clientWidth / 2,
          y: rect.top + viewport.clientHeight / 2,
        };
    const svg = viewport.querySelector<SVGSVGElement>(".sheet > svg");
    let designPoint: Point | null = event ? null : visibleCenter();
    if (event && svg?.getScreenCTM()) {
      const p = new DOMPoint(point.x, point.y).matrixTransform(
        svg.getScreenCTM()!.inverse(),
      );
      if (
        Number.isFinite(p.x) &&
        Number.isFinite(p.y) &&
        p.x >= 0 &&
        p.x <= screen.width &&
        p.y >= 0 &&
        p.y <= screen.height
      ) {
        designPoint = {
          x: snapEnabled && !event.altKey ? snapCoordinate(p.x, gridSize) : p.x,
          y: snapEnabled && !event.altKey ? snapCoordinate(p.y, gridSize) : p.y,
        };
        designPoint.x = Math.max(0, Math.min(screen.width, designPoint.x));
        designPoint.y = Math.max(0, Math.min(screen.height, designPoint.y));
      }
    }
    const objectId = event
      ? ((event.target as Element)
          .closest("[data-object-id]")
          ?.getAttribute("data-object-id") ?? null)
      : (selectedIds[0] ?? null);
    oncontextrequest({ objectId, origin: viewport, point, designPoint });
  }
  function releaseSpace(event: KeyboardEvent) {
    if (event.code === "Space") space = false;
    // こだまはキーを離した後に来るので、押し続けた場合も離した時点から待つ。
    if (
      keyContextUntil > 0 &&
      (event.key === "ContextMenu" || event.key === "F10")
    )
      keyContextUntil = performance.now() + KEY_CONTEXT_ECHO_MS;
  }
  function down(event: PointerEvent) {
    if (!editable || !event.isPrimary || !viewport) return;
    if (event.button !== 0 && event.button !== 1) return;
    if (placing && !hand && !space && event.button === 0) {
      event.preventDefault();
      event.stopPropagation();
      placementDown = {
        pointer: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        point: palettePoint(event),
      };
      viewport.setPointerCapture(event.pointerId);
      return;
    }
    if (!hand && !space && !placing && event.button === 0) {
      const target = event.target as Element;
      const start = canvasPoint(event);
      if (
        start &&
        target.closest(".sheet") &&
        !target.closest(
          "[data-object-id],[data-resize-object-id],[data-vertex-object-id]",
        )
      ) {
        event.preventDefault();
        event.stopPropagation();
        // Settle numeric blur commits before this gesture captures its model snapshot.
        flushSync(() => viewport?.focus({ preventScroll: true }));
        range = {
          pointer: event.pointerId,
          start,
          current: start,
          client: { x: event.clientX, y: event.clientY },
          additive: event.shiftKey || event.ctrlKey || event.metaKey,
          active: false,
        };
        viewport.setPointerCapture(event.pointerId);
        return;
      }
    }
    if (!hand && !space && event.button !== 1) {
      if (!(event.target as Element).closest('[tabindex="0"]'))
        viewport.focus({ preventScroll: true });
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    viewport.focus({ preventScroll: true });
    viewport.setPointerCapture(event.pointerId);
    cancelRange();
    pan = {
      pointer: event.pointerId,
      id: screen.id,
      start: { x: event.clientX, y: event.clientY },
      scroll: { x: viewport.scrollLeft, y: viewport.scrollTop },
    };
  }
  function move(event: PointerEvent) {
    if (range?.pointer === event.pointerId) {
      event.preventDefault();
      event.stopPropagation();
      const point = canvasPoint(event, true);
      if (point)
        range = {
          ...range,
          current: point,
          active:
            range.active ||
            Math.hypot(
              event.clientX - range.client.x,
              event.clientY - range.client.y,
            ) >= 5,
        };
      return;
    }
    if (placing && !hand && !space && !pan) {
      placementPoint = palettePoint(event);
      if (drawing) hoverDraw(event);
    }
    if (
      !pan ||
      !viewport ||
      pan.pointer !== event.pointerId ||
      pan.id !== screen.id
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    viewport.scrollLeft = pan.scroll.x - (event.clientX - pan.start.x);
    viewport.scrollTop = pan.scroll.y - (event.clientY - pan.start.y);
    remember();
  }
  function up(event: PointerEvent) {
    if (range?.pointer === event.pointerId) {
      move(event);
      const finished = range!;
      cancelRange();
      event.preventDefault();
      event.stopPropagation();
      if (editable && !placing) {
        if (finished.active)
          onrangeselect(
            objectsInRange(screen.objects, finished.start, finished.current),
            finished.additive,
          );
        else onselect(null, finished.additive, true);
      }
      return;
    }
    if (placementDown?.pointer === event.pointerId) {
      const previous = placementDown;
      placementDown = null;
      event.preventDefault();
      event.stopPropagation();
      if (viewport?.hasPointerCapture(event.pointerId))
        viewport.releasePointerCapture(event.pointerId);
      const point = palettePoint(event);
      if (
        editable &&
        placing &&
        !hand &&
        !space &&
        Math.hypot(event.clientX - previous.x, event.clientY - previous.y) < 5
      ) {
        if (drawing) clickDraw(event);
        else if (previous.point && point) onplacepoint(point);
      }
      return;
    }
    if (!pan || pan.pointer !== event.pointerId) return;
    move(event);
    pan = null;
    event.stopPropagation();
    if (viewport?.hasPointerCapture(event.pointerId))
      viewport.releasePointerCapture(event.pointerId);
  }
  function cancelPan() {
    const previous = pan;
    pan = null;
    if (!previous || !viewport) return;
    if (previous.id === screen.id) {
      viewport.scrollLeft = previous.scroll.x;
      viewport.scrollTop = previous.scroll.y;
      remember();
    }
    if (viewport.hasPointerCapture(previous.pointer))
      viewport.releasePointerCapture(previous.pointer);
  }
</script>

<svelte:window
  ondragend={() => (dropPoint = null)}
  onkeyup={releaseSpace}
  onblur={() => {
    space = false;
    cancelPan();
    cancelRange();
    cancelPlacementPointer();
  }}
/>
<div
  class="canvas-workspace"
  class:rulers={editable && showRulers}
  class:preview={!editable}
>
  {#if editable && showRulers}
    <div class="ruler-corner" aria-hidden="true" title="design unit">du</div>
    <div class="ruler-top">
      <Ruler
        axis="x"
        length={size.width + (viewport?.clientLeft ?? 0)}
        origin={layout.x - (stored?.left ?? 0) + (viewport?.clientLeft ?? 0)}
        {scale}
        extent={screen.width}
      />
    </div>
    <div class="ruler-left">
      <Ruler
        axis="y"
        length={size.height + (viewport?.clientTop ?? 0)}
        origin={layout.y - (stored?.top ?? 0) + (viewport?.clientTop ?? 0)}
        {scale}
        extent={screen.height}
      />
    </div>
  {/if}
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (スクロール領域をキーボードと Space パンで操作するためのフォーカス先) -->
  <div
    bind:this={viewport}
    class="viewport"
    class:panning
    class:selecting={!!range}
    class:placing={placing && !panning}
    class:preview={!editable}
    class:drop-ready={!!dropPoint}
    role="region"
    aria-label="キャンバス操作領域"
    aria-roledescription="工程図キャンバス"
    tabindex="0"
    oncontextmenu={requestContext}
    onkeydowncapture={key}
    onpointerdowncapture={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={() => {
      cancelPan();
      cancelRange();
      cancelPlacementPointer();
    }}
    onpointerleave={() => {
      if (!pan) {
        placementPoint = null;
        drawHover = null;
      }
    }}
    onlostpointercapture={() => {
      if (range) cancelRange();
      if (pan) cancelPan();
      if (placementDown) cancelPlacementPointer();
    }}
    onscroll={() => {
      cancelRange();
      cancelPlacementPointer();
      remember();
    }}
    ondragover={dragOver}
    ondrop={dropPart}
    ondragleave={(event) => {
      if (
        !(event.relatedTarget instanceof Node) ||
        !viewport?.contains(event.relatedTarget)
      )
        dropPoint = null;
    }}
  >
    <div
      class="world"
      style:width={`${layout.worldWidth}px`}
      style:height={`${layout.worldHeight}px`}
    >
      <div
        class="sheet"
        data-testid="canvas-sheet"
        style:left={`${layout.x}px`}
        style:top={`${layout.y}px`}
        style:width={`${layout.width}px`}
        style:height={`${layout.height}px`}
      >
        {#key screen.id}
          <Renderer
            {onopentrend}
            {onopenequipment}
            {onpresswrite}
            {pressMarks}
            {tagout}
            {tableSelections}
            {ontableselect}
            {ontableaction}
            {onnavigate}
            {buzzerAvailable}
            bind:this={renderer}
            {screen}
            {symbols}
            {screens}
            {currentScreenId}
            {images}
            {editable}
            blinkStill={editable}
            {selectedIds}
            {showGrid}
            {snapEnabled}
            {gridSize}
            {onbeforeedit}
            {onselect}
            {onmove}
            {onresize}
            {onvertexmove}
            {onvertexconnect}
            {equipmentContext}
            {readings}
            {trends}
          />
        {/key}
        {#if rangeBox && editable}
          <div
            class="selection-range"
            data-testid="selection-range"
            aria-hidden="true"
            style:left={`${rangeBox.x * scale}px`}
            style:top={`${rangeBox.y * scale}px`}
            style:width={`${rangeBox.width * scale}px`}
            style:height={`${rangeBox.height * scale}px`}
          ></div>
        {/if}
        {#if draftPoints && !panning}
          <!-- `.sheet > svg` は描画の svg だけを指すので、作図の svg は包む。 -->
          <div class="line-draft" data-testid="line-draft" aria-hidden="true">
            <svg
              viewBox={`0 0 ${screen.width} ${screen.height}`}
              preserveAspectRatio="none"
            >
              {#if draftPoints.length > 1}
                <polyline
                  points={draftPoints.map((p) => `${p.x},${p.y}`).join(" ")}
                  stroke-width={LINE_DRAW_STROKE[drawLine ?? "line"]}
                />
              {/if}
              {#if lineDraft?.start}
                <circle
                  class="connection-snap"
                  data-snap-end="start"
                  data-snap-target-id={lineDraft.start.targetObjectId}
                  data-snap-anchor={lineDraft.start.anchor}
                  data-snap-at={lineDraft.start.at}
                  cx={lineDraft.points[0].x}
                  cy={lineDraft.points[0].y}
                  r={(lineDraft.start.at === undefined ? 10 : 6) / scale}
                  stroke-width={2 / scale}
                />
              {/if}
              {#if drawHover?.snap}
                <circle
                  class="connection-snap"
                  data-snap-end={lineDraft ? "end" : "start"}
                  data-snap-target-id={drawHover.snap.connection.targetObjectId}
                  data-snap-anchor={drawHover.snap.connection.anchor}
                  data-snap-at={drawHover.snap.connection.at}
                  cx={drawHover.snap.point.x}
                  cy={drawHover.snap.point.y}
                  r={(centeredSnap(drawHover.snap) ? 10 : 6) / scale}
                  stroke-width={2 / scale}
                />
              {/if}
            </svg>
          </div>
        {/if}
        {#if marker && editable}
          <div
            class="drop-marker"
            aria-hidden="true"
            style:left={`${marker.x * scale}px`}
            style:top={`${marker.y * scale}px`}
          >
            ＋
          </div>
        {/if}
      </div>
    </div>
  </div>
  {#if editable && screen.objects.length && !screen.objects.some((object) => object.visible !== false)}
    <p class="empty-visibility" role="status">
      表示中の配置がありません。レイヤーから再表示できます。
    </p>
  {/if}
</div>

<style>
  .empty-visibility {
    position: absolute;
    top: 56px;
    left: 50%;
    transform: translateX(-50%);
    max-width: calc(100% - 48px);
    color: var(--banto-text-muted);
    background: var(--banto-surface);
    padding: 4px 8px;
    font-size: 12px;
    pointer-events: none;
  }
  .selecting,
  .selecting :global(svg),
  .selecting :global(svg *) {
    cursor: crosshair !important;
  }
  .selection-range {
    position: absolute;
    box-sizing: border-box;
    border: 1px solid var(--banto-primary);
    background: color-mix(in srgb, var(--banto-primary) 12%, transparent);
    pointer-events: none;
  }

  .viewport.drop-ready {
    border-color: var(--banto-primary);
  }
  .line-draft {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }
  .line-draft svg {
    display: block;
    width: 100%;
    height: 100%;
    overflow: visible;
  }
  .line-draft polyline {
    fill: none;
    stroke: var(--banto-primary);
    stroke-linecap: round;
    stroke-linejoin: round;
    opacity: 0.6;
  }
  .line-draft .connection-snap {
    fill: none;
    stroke: var(--banto-primary);
  }
  .drop-marker {
    position: absolute;
    transform: translate(-50%, -50%);
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border: 2px solid var(--banto-primary);
    color: var(--banto-primary);
    background: var(--banto-surface);
    border-radius: 50%;
    pointer-events: none;
    font: bold 20px sans-serif;
  }
  .viewport:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .canvas-workspace {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    width: 100%;
    min-width: 0;
    height: clamp(280px, calc(100dvh - 340px), 740px);
  }
  .canvas-workspace.rulers {
    grid-template-columns: 22px minmax(0, 1fr);
    grid-template-rows: 22px minmax(0, 1fr);
  }
  .ruler-corner {
    grid-area: 1 / 1;
    font:
      9px ui-monospace,
      monospace;
    color: var(--banto-text-muted);
    display: grid;
    place-items: center;
  }
  .ruler-top {
    grid-area: 1 / 2;
    min-width: 0;
    overflow: hidden;
  }
  .ruler-left {
    grid-area: 2 / 1;
    min-height: 0;
    overflow: hidden;
  }
  .rulers .viewport {
    grid-area: 2 / 2;
  }
  .viewport {
    box-sizing: border-box;
    min-width: 0;
    min-height: 0;
    width: 100%;
    height: 100%;
    overflow: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-bg);
    position: relative;
  }
  .viewport.preview {
    /* WebView2 のスクロールバーが表示領域を変え、fit 倍率へ戻る循環を防ぐ。 */
    overflow: hidden;
  }
  .canvas-workspace.preview {
    height: clamp(280px, calc(100dvh - 220px), 850px);
  }
  @media (min-width: 1100px) {
    .canvas-workspace,
    .canvas-workspace.preview {
      flex: 1;
      height: auto;
      min-height: 280px;
    }
  }
  .world {
    position: relative;
  }
  .sheet {
    position: absolute;
    outline: 1px solid var(--banto-border);
    background: #0b1220;
    box-shadow: 0 2px 12px #0003;
  }
  .placing,
  .placing :global(svg),
  .placing :global(svg *) {
    cursor: crosshair !important;
  }
  .panning {
    cursor: grab;
    touch-action: none;
  }
  .panning :global(svg),
  .panning :global(svg *) {
    cursor: grab !important;
  }
</style>
