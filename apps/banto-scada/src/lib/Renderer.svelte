<script lang="ts">
  import type { TrendDefinition } from "./trend-definitions";
  import {
    resolveConnectionObjects,
    connectedVertex,
    type ConnectionEnd,
    type EndpointConnection,
  } from "./connections";
  import {
    CONNECTION_SNAP_PX,
    findConnectionSnap,
    centeredSnap,
    snappableEndpoint,
    withConnection,
    type ConnectionSnap,
  } from "./connection-snap";
  import type { EquipmentContext } from "./symbol-slots";
  import { previewEquipmentLink } from "./equipment-read-details";
  import { untrack } from "svelte";
  import {
    polygonHitStrokeWidth,
    polygonLocalPoints,
    polygonPointsAttribute,
  } from "./polygon";
  import {
    dragPolygonVertex,
    polygonLayout,
    previewPolygonVertex,
    reframedPolygonVertex,
  } from "./polygon-frame";
  import {
    getBounds,
    getLocalBounds,
    isAreaShape,
    type Point,
    type PolylineObject,
    type Screen,
    type ScreenObject,
    type SymbolDefinition,
    type NavTarget,
  } from "./project";
  import {
    objectToWorld,
    worldToObject,
    placementVector,
    isFlipped,
    rotationTransform,
    moveRotatedVertex,
    replaceRotatedVertex,
    resizeRotated,
    rotatedResizeCursor,
  } from "./rotation";
  import { dragOffset, vertexPosition, nextGridCoordinate } from "./snap";
  import {
    resizeGeometry,
    resizeHandles,
    handlePoint,
    type Geometry,
    type ResizeHandle,
  } from "./resize";
  import { canvasColors } from "./canvas-colors";
  import { compositedOpacity } from "./opacity";
  import ScreenView from "./ScreenView.svelte";
  import ScreenBackground from "./ScreenBackground.svelte";
  import ObjectPainting from "./ObjectPainting.svelte";
  import PressWriteTargets from "./PressWriteTargets.svelte";
  import TagMarks from "./TagMarks.svelte";
  import { pressTagBlock, type TagoutDisplay } from "./tagout-marks";
  import TableBatchTargets from "./TableBatchTargets.svelte";
  import { tableSelectionKey, type TablePlacement } from "./table-batch-run";
  import {
    pressMarkKey,
    pressWriteTargets,
    screenTablePressTargets,
    type PressWriteRequest,
    type PressWriteTarget,
  } from "./press-write";
  import type { LiveTrendHost } from "./history/live-trend-state.svelte";
  import { livePlacementPath, type LiveRegion } from "./history/live-demand";
  import LineJunctionDots from "./LineJunctionDots.svelte";
  import BoolColorBadge from "./BoolColorBadge.svelte";
  import { screenJunctions } from "./line-junction";
  import { resolveScreenStatePaint } from "./state-color";
  import { presentShapeLabel } from "./screen-bool-display";
  import { screenHopPaths } from "./line-hop";
  import type { TagReadings } from "./tag-presentation";
  import {
    navButtonAction,
    navTargetLabel,
    type NavHistoryState,
  } from "./nav-button";
  let {
    screen,
    symbols = [],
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
    currentScreenId,
    navHistory,
    buzzerAvailable = false,
    alarmListAvailable = true,
    live,
    liveRegion = "main",
    embeddedTrendLinks = false,
    screens = [],
    equipmentContext,
    images,
    readings,
    editable = false,
    blinkStill = false,
    selectedIds = [],
    showGrid = false,
    snapEnabled = false,
    gridSize = 10,
    onbeforeedit,
    onresize,
    onvertexmove,
    onvertexconnect,
    onselect,
    onmove,
  }: {
    screen: Screen | SymbolDefinition;
    symbols?: SymbolDefinition[];
    trends?: readonly TrendDefinition[];
    /** 履歴を開く。埋め込みの画面の中の配置（`embeddedTrendLinks` のときだけ）は、埋め込み元の画面 ID を添えて呼ぶ。 */
    onopentrend?: (objectId: string, screenId?: string) => void;
    /** 埋め込みの画面の中のトレンドからも履歴を開く（運転表示だけ、#359 L5a）。表示確認の埋め込みは従来どおり押せない。 */
    embeddedTrendLinks?: boolean;
    /** 表示プレビューで、機器を関連付けた Symbol を押したときに呼ぶ。編集中は呼ばない。 */
    /** `placement` は押した配置（段階3の運転操作の要求に使う）。 */
    onopenequipment?: (
      equipmentId: string,
      origin: SVGElement,
      placement: { screenId: string; objectId: string },
    ) => void;
    /**
     * 機器を関連付けた Symbol の中の `press: "write"` の要素を押したとき（#312 W1b）。
     * 配置の機器の slot が書ける形の要素だけ。無ければ要素も機器の小窓になる。
     */
    onpresswrite?: (request: PressWriteRequest, origin: SVGElement) => void;
    /** 画面の要素から書いた最後の結果が `ok` 以外のときの理由（鍵は `pressMarkKey`）。 */
    pressMarks?: Readonly<Record<string, string>>;
    /**
     * 札の写し（equipment-tagout §7、#315 T4b）。札の機器の Symbol の配置に印を
     * 重ね、画面の上の入力（#312）を押せない見た目にする。表示プレビュー・運転表示・
     * Runtime だけが渡す（編集中は出さない）。
     */
    tagout?: TagoutDisplay;
    /** 画面直下の表の選んだ行（鍵は `tableSelectionKey`、#312 W4d）。 */
    tableSelections?: Readonly<Record<string, readonly number[]>>;
    /** 画面直下の表の行のチェックを押したとき。`ontableaction` と組で渡す。 */
    ontableselect?: (placement: TablePlacement, row: number) => void;
    /** 画面直下の表の一括のボタンを押したとき。無ければチェックとボタンは押せない。 */
    ontableaction?: (
      placement: TablePlacement,
      actionIndex: number,
      origin: SVGElement,
    ) => void;
    /** 表示確認で、画面切替ボタンを押したときに行き先で呼ぶ。編集中は呼ばない。戻る・進むは `navHistory` で動けるときだけ。 */
    onnavigate?: (target: NavTarget) => void;
    /** 画面切替ボタンの強調に使う表示中の画面。省略時は描く画面自身（運転表示のヘッダー・フッターは主画面を渡す）。 */
    currentScreenId?: string;
    /** 運転表示の履歴。省略時（プレビュー）は戻る・進むを押せない。 */
    navHistory?: NavHistoryState;
    /** ブザー停止を送れる（警報の host がある）。無ければブザー停止のボタンは押せない。 */
    buzzerAvailable?: boolean;
    /** アラーム一覧の窓を開ける端末（画面に置く一覧の「一覧を開く」）。 */
    alarmListAvailable?: boolean;
    /** トレンドの常時表示（#359 L4c・L5）。運転表示の主画面・枠に渡す（画面の配置と埋め込みの中の配置が受ける）。 */
    live?: LiveTrendHost;
    /** 常時表示の配置の path の領域（主画面・ヘッダー・フッター）。 */
    liveRegion?: LiveRegion;
    screens?: Screen[];
    equipmentContext?: EquipmentContext;
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    readings?: TagReadings;
    editable?: boolean;
    /**
     * 状態の点滅（#310）を止めて枠の印で示す。編集画面の描画（本体・ミニマップ）で渡す。
     * 編集操作の可否（`editable`）とは別の指定。読取の無い所として、真偽・状態の表示を
     * 持つ Text の元の文言も出す（#598 D3 の C）。
     */
    blinkStill?: boolean;
    selectedIds?: string[];
    showGrid?: boolean;
    snapEnabled?: boolean;
    gridSize?: number;
    onbeforeedit?: () => boolean;
    onresize?: (id: string, geometry: Geometry) => void;
    onvertexmove?: (id: string, index: number, point: Point) => void;
    /**
     * 線の端を anchor へ吸着させて離した（#306 E3）。`set-line-connection` を 1 回送り、
     * 端点は確定の追従で anchor へ移る（Undo 1 回）。未指定なら吸着しない。
     */
    onvertexconnect?: (
      id: string,
      endpoint: ConnectionEnd,
      connection: EndpointConnection,
    ) => void;
    onselect?: (
      id: string | null,
      additive: boolean,
      preserve: boolean,
    ) => string[];
    onmove?: (ids: string[], dx: number, dy: number) => void;
  } = $props();
  // 分岐の点は画面直下の線だけ（Symbol 定義の中は対象外）。ドラッグ中もプレビューの位置に従う。
  // 接続のプレビューがないドラッグは `position()` が移動量を足すので、ここでも同じ量を足す。
  const junctions = $derived(
    "background" in screen
      ? screenJunctions(
          screen.objects.map((object) => draggedObject(object)),
          readings,
        )
      : new Map(),
  );
  function draggedObject(object: ScreenObject): ScreenObject {
    const preview = previewObject(object);
    return editable && !connectionPreviews && drag?.ids.includes(object.id)
      ? { ...preview, x: preview.x + drag.dx, y: preview.y + drag.dy }
      : preview;
  }
  // 交差のまたぎも同じく画面直下の線だけ。画面の `lineHops` があるときだけ計算する。
  const hopStyle = $derived(
    "background" in screen ? screen.lineHops : undefined,
  );
  const hops = $derived(
    hopStyle
      ? screenHopPaths(
          screen.objects.map((object) => draggedObject(object)),
          hopStyle,
        )
      : new Map<string, string>(),
  );
  // 札の写しは編集中には使わない（#315 T4b、表示プレビュー・運転表示・Runtime だけ）。
  const shownTagout = $derived(editable ? undefined : tagout);
  // 表示プレビューで、機器を関連付けた Symbol を読取詳細の小窓への入口にする。
  // 関連付けのない Symbol と、存在しない機器を指す Symbol は無反応のまま。
  function equipmentLink(object: ScreenObject) {
    return editable || !onopenequipment
      ? undefined
      : previewEquipmentLink(object.shape, equipmentContext?.equipment);
  }
  // 表示プレビューで、行き先が画面の画面切替ボタンを押せる入口にする。
  // 未設定と、履歴で動けない戻る・進む（プレビューでは常に）は押せない（薄く描く）。
  function navLink(object: ScreenObject) {
    if (editable || !onnavigate || object.shape.type !== "navButton")
      return undefined;
    const target = navButtonAction(
      object.shape,
      true,
      navHistory,
      buzzerAvailable,
    );
    return target
      ? {
          target,
          key: target.kind === "screen" ? target.screenId : target.kind,
          label: `${object.shape.label || "画面切替"}：${
            target.kind === "back"
              ? "前の画面へ戻る"
              : target.kind === "alarmList"
                ? "アラーム一覧を開く"
                : target.kind === "operationList"
                  ? "操作履歴を開く"
                  : target.kind === "silenceBuzzer"
                    ? "ブザーを止める"
                    : target.kind === "print"
                      ? "画面を印刷する"
                      : target.kind === "forward"
                        ? "次の画面へ進む"
                        : `${navTargetLabel(target, screens)}へ移る`
          }`,
        }
      : undefined;
  }
  function navigate(target: NavTarget, event: Event) {
    event.stopPropagation();
    onnavigate?.(target);
  }
  /** 機器を関連付けた Symbol の配置の、押すとその場で書く要素（#312 W1b・切替スイッチは W2b）。 */
  function pressTargets(
    object: ScreenObject,
    equipmentId: string,
  ): { definition: SymbolDefinition; targets: PressWriteTarget[] } | null {
    if (editable || !onpresswrite || object.shape.type !== "symbol")
      return null;
    const symbolId = object.shape.symbolId;
    const definition = symbols.find((item) => item.id === symbolId);
    if (!definition) return null;
    const targets = pressWriteTargets(
      definition,
      equipmentId,
      equipmentContext,
    );
    return targets.length ? { definition, targets } : null;
  }
  /**
   * 画面直下の表の、押すとその場で書くセル（#312 W3b）。機器の文脈はセルの
   * `equipmentSlot` から取り、`objectId` は表の配置。Symbol 定義の編集中の表は無し。
   */
  function tablePressTargets(object: ScreenObject): PressWriteTarget[] {
    if (
      editable ||
      !onpresswrite ||
      !("background" in screen) ||
      object.shape.type !== "table" ||
      !("width" in object)
    )
      return [];
    return screenTablePressTargets(
      object.shape,
      object.width,
      object.height,
      equipmentContext,
    );
  }
  /** 画面直下の表で行を選んで一括を押せるか（#312 W4d）。 */
  function tableBatchable(object: ScreenObject): boolean {
    return (
      !editable &&
      !!ontableaction &&
      !!ontableselect &&
      "background" in screen &&
      object.shape.type === "table" &&
      !!object.shape.select &&
      "width" in object
    );
  }
  function equipmentCode(id: string): string {
    return (
      equipmentContext?.equipment?.find((item) => item.id === id)?.code ?? ""
    );
  }
  function openEquipment(id: string, objectId: string, event: Event) {
    event.stopPropagation();
    onopenequipment?.(id, event.currentTarget as SVGElement, {
      screenId: screen.id,
      objectId,
    });
  }
  const background = $derived(
    "background" in screen ? screen.background : "#0b1220",
  );
  const colors = $derived(canvasColors(background));
  let svgElement = $state<SVGSVGElement>();
  let viewScale = $state(1);
  const handleHalfSize = $derived(5 / viewScale);
  $effect(() => {
    const svg = svgElement;
    // viewBox 変更時も、CSS のサイズが同じなら ResizeObserver だけでは検知できない。
    screen.width;
    screen.height;
    if (!svg) return;
    const update = () => {
      const matrix = svg.getScreenCTM();
      const scale = matrix ? Math.hypot(matrix.a, matrix.b) : 1;
      viewScale = scale > 0 ? scale : 1;
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(svg);
    return () => observer.disconnect();
  });
  let textDescriptions = $state<Record<string, string>>({});
  let interactionOwner = $state.raw<Screen | SymbolDefinition | null>(null);
  let drag = $state<{
    ids: string[];
    pointer: number;
    startX: number;
    startY: number;
    dx: number;
    dy: number;
    anchor: Point;
  } | null>(null);
  const gridId = $props.id();
  let vertexDrag = $state<{
    id: string;
    index: number;
    pointer: number;
    start: Point;
    origin: Point;
    original: Point;
    current: Point;
  } | null>(null);
  /** 線の端のドラッグ中に吸着している anchor（#306 E3）。 */
  let vertexSnap = $state.raw<ConnectionSnap | null>(null);
  let resizeDrag = $state<{
    id: string;
    handle: ResizeHandle;
    pointer: number;
    start: Point;
    original: Geometry & { rotation: number; flipX?: boolean; flipY?: boolean };
    current: Geometry;
  } | null>(null);
  function resizeKey(
    event: KeyboardEvent,
    id: string,
    geometry: Geometry & { rotation: number; flipX?: boolean; flipY?: boolean },
    handle: ResizeHandle,
  ) {
    if (
      !editable ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      resizeDrag
    )
      return;
    const vectors: Record<string, Point> = {
      ArrowLeft: { x: -1, y: 0 },
      ArrowRight: { x: 1, y: 0 },
      ArrowUp: { x: 0, y: -1 },
      ArrowDown: { x: 0, y: 1 },
    };
    const direction = vectors[event.key];
    if (!direction) return;
    if (onbeforeedit && !onbeforeedit()) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    const current = screen.objects.find((object) => object.id === id);
    if (
      !current ||
      current.locked ||
      current.visible === false ||
      !("width" in current)
    )
      return;
    geometry = {
      x: current.x,
      rotation: current.rotation,
      flipX: current.flipX,
      flipY: current.flipY,
      y: current.y,
      width: current.width,
      height: current.height,
    };
    if (current.rotation || isFlipped(current)) {
      const p = handlePoint(geometry, handle);
      const edge = objectToWorld(current, {
        x: p.x - current.x,
        y: p.y - current.y,
      });
      let delta = {
        x: direction.x * (event.shiftKey ? 10 : 1),
        y: direction.y * (event.shiftKey ? 10 : 1),
      };
      if (snapEnabled) {
        if (handle.length === 1) {
          const normal = placementVector(
            current,
            handle === "e" || handle === "w" ? { x: 1, y: 0 } : { x: 0, y: 1 },
          );
          const projected = delta.x * normal.x + delta.y * normal.y;
          if (Math.abs(projected) < 1e-12) return;
          const axis = Math.abs(normal.x) >= Math.abs(normal.y) ? "x" : "y";
          const travel = projected * normal[axis];
          const distance =
            (nextGridCoordinate(edge[axis], travel, gridSize) - edge[axis]) /
            normal[axis];
          delta = { x: normal.x * distance, y: normal.y * distance };
        } else {
          if (direction.x)
            delta.x =
              nextGridCoordinate(edge.x, direction.x, gridSize) - edge.x;
          if (direction.y)
            delta.y =
              nextGridCoordinate(edge.y, direction.y, gridSize) - edge.y;
        }
      }
      onresize?.(id, resizeRotated(current, handle, delta, null));
      return;
    }
    const edge = handlePoint(geometry, handle);
    const amount = event.shiftKey ? 10 : 1;
    const delta = { x: direction.x * amount, y: direction.y * amount };
    if (snapEnabled) {
      if (direction.x)
        delta.x = nextGridCoordinate(edge.x, direction.x, gridSize) - edge.x;
      if (direction.y)
        delta.y = nextGridCoordinate(edge.y, direction.y, gridSize) - edge.y;
    }
    onresize?.(
      id,
      resizeGeometry(geometry, handle, delta, snapEnabled ? gridSize : null),
    );
  }
  $effect(() => {
    if (
      (drag || vertexDrag || resizeDrag) &&
      (!editable || interactionOwner !== screen)
    )
      untrack(cancelInteraction);
  });
  function cancelDrag() {
    interactionOwner = null;
    drag = null;
    vertexDrag = null;
    vertexSnap = null;
    resizeDrag = null;
  }
  export function isInteracting() {
    return !!(drag || vertexDrag || resizeDrag);
  }
  export function cancelInteraction() {
    const pointers = [drag?.pointer, vertexDrag?.pointer, resizeDrag?.pointer];
    cancelDrag();
    for (const pointer of pointers)
      if (pointer !== undefined && svgElement?.hasPointerCapture(pointer))
        svgElement.releasePointerCapture(pointer);
  }
  function cancelKey(event: KeyboardEvent) {
    if (event.key === "Escape" && (drag || vertexDrag || resizeDrag)) {
      event.preventDefault();
      cancelInteraction();
    }
  }
  function rawPreviewObject(object: ScreenObject): ScreenObject {
    if ("width" in object && resizeDrag?.id === object.id)
      return { ...object, ...resizeDrag.current };
    if (
      "width" in object &&
      object.shape.type === "polygon" &&
      vertexDrag?.id === object.id
    )
      return previewPolygonVertex(
        { ...object, shape: object.shape },
        vertexDrag.index,
        vertexDrag.current,
      );
    if ("width" in object || vertexDrag?.id !== object.id) return object;
    const geometry = replaceRotatedVertex(
      object,
      vertexDrag.index,
      vertexDrag.current,
    );
    return {
      ...object,
      x: geometry.x,
      y: geometry.y,
      shape: { ...object.shape, points: geometry.points },
    };
  }

  /** 線の端から参照されている配置の id。作り直しはここに入る多角形だけに当てる。 */
  const connectionTargetIds = $derived(
    new Set(
      screen.objects.flatMap((object) =>
        object.shape.type === "polyline" && object.shape.connections
          ? [
              object.shape.connections.start?.targetObjectId,
              object.shape.connections.end?.targetObjectId,
            ].filter((id): id is string => id !== undefined)
          : [],
      ),
    ),
  );
  /**
   * 接続の解決へ渡す候補。線から参照されている多角形の頂点をドラッグ中は、確定
   * （`move-vertex`）と同じく枠を作り直した形にし、途中と確定で anchor と端点を
   * 一致させる。作り直しが拒否される形は例外にして、下の catch で確定済みの形を
   * 表示する。参照されていない多角形は従来の途中の形（`previewPolygonVertex`）のまま。
   */
  function connectionCandidate(object: ScreenObject): ScreenObject {
    if (
      vertexSnap &&
      vertexDrag?.id === object.id &&
      object.shape.type === "polyline"
    )
      // 確定の `set-line-connection` と同じく保存済みの線へ接続を足す。途中の頂点は
      // グリッドで反対の端に重なることがあり、それで有効な anchor を落とさない。
      return withConnection(object as PolylineObject, vertexSnap);
    if (
      "width" in object &&
      object.shape.type === "polygon" &&
      vertexDrag?.id === object.id &&
      connectionTargetIds.has(object.id)
    ) {
      const frame = reframedPolygonVertex(
        { ...object, shape: object.shape },
        vertexDrag.index,
        vertexDrag.current,
      );
      if (!frame.ok) throw new Error(frame.reason);
      return frame.object;
    }
    return rawPreviewObject(object);
  }

  const connectionPreviews = $derived.by(() => {
    if (
      !editable ||
      (!vertexSnap &&
        !screen.objects.some(
          (o) => o.shape.type === "polyline" && o.shape.connections,
        ))
    )
      return null;
    try {
      const candidates = screen.objects.map((object) => {
        const visual = connectionCandidate(object);
        return drag?.ids.includes(object.id)
          ? { ...visual, x: visual.x + drag.dx, y: visual.y + drag.dy }
          : visual;
      });
      return new Map(
        resolveConnectionObjects(candidates).map((object) => [
          object.id,
          object,
        ]),
      );
    } catch {
      // Invalid/locked pointer candidates stay at the last committed geometry.
      // The command reports the concrete rejection on commit.
      return new Map(screen.objects.map((object) => [object.id, object]));
    }
  });
  function previewObject(object: ScreenObject): ScreenObject {
    return connectionPreviews?.get(object.id) ?? rawPreviewObject(object);
  }

  function vertexKey(
    event: KeyboardEvent,
    object: ScreenObject,
    index: number,
  ) {
    if (
      !editable ||
      object.locked ||
      object.visible === false ||
      (object.shape.type !== "polyline" && object.shape.type !== "polygon") ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey
    )
      return;
    const vector: Record<string, Point> = {
      ArrowLeft: { x: -1, y: 0 },
      ArrowRight: { x: 1, y: 0 },
      ArrowUp: { x: 0, y: -1 },
      ArrowDown: { x: 0, y: 1 },
    };
    const direction = vector[event.key];
    if (!direction) return;
    if (onbeforeedit && !onbeforeedit()) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    const current = screen.objects.find((item) => item.id === object.id);
    if (
      current &&
      !current.locked &&
      current.visible !== false &&
      "width" in current &&
      current.shape.type === "polygon" &&
      current.shape.points[index]
    ) {
      // 多角形は画面上の座標で動かし、今の枠の左上を原点とする実寸へ戻す。
      const layout = polygonLayout({ ...current, shape: current.shape });
      const vertex = current.shape.points[index];
      const start = objectToWorld(layout, {
        x: vertex.x * current.width,
        y: vertex.y * current.height,
      });
      const amount = event.shiftKey ? 10 : 1;
      const target = { ...start };
      if (direction.x)
        target.x = snapEnabled
          ? nextGridCoordinate(start.x, direction.x, gridSize)
          : start.x + direction.x * amount;
      if (direction.y)
        target.y = snapEnabled
          ? nextGridCoordinate(start.y, direction.y, gridSize)
          : start.y + direction.y * amount;
      onvertexmove?.(object.id, index, worldToObject(layout, target));
      return;
    }
    if (
      !current ||
      current.locked ||
      current.visible === false ||
      current.shape.type !== "polyline" ||
      !current.shape.points[index] ||
      connectedVertex(current, index)
    )
      return;
    if (current.rotation || isFlipped(current)) {
      const start = objectToWorld(current, current.shape.points[index]);
      const amount = event.shiftKey ? 10 : 1;
      const target = { ...start };
      if (direction.x)
        target.x = snapEnabled
          ? nextGridCoordinate(start.x, direction.x, gridSize)
          : start.x + direction.x * amount;
      if (direction.y)
        target.y = snapEnabled
          ? nextGridCoordinate(start.y, direction.y, gridSize)
          : start.y + direction.y * amount;
      onvertexmove?.(object.id, index, worldToObject(current, target));
      return;
    }
    const original = current.shape.points[index],
      point = { ...original };
    if (snapEnabled) {
      if (direction.x)
        point.x =
          nextGridCoordinate(current.x + point.x, direction.x, gridSize) -
          current.x;
      if (direction.y)
        point.y =
          nextGridCoordinate(current.y + point.y, direction.y, gridSize) -
          current.y;
    } else {
      point.x += direction.x * (event.shiftKey ? 10 : 1);
      point.y += direction.y * (event.shiftKey ? 10 : 1);
    }
    onvertexmove?.(object.id, index, point);
  }
  function point(event: PointerEvent) {
    const svg = event.currentTarget as SVGSVGElement;
    const matrix = svg.getScreenCTM();
    if (!matrix) return null;
    return new DOMPoint(event.clientX, event.clientY).matrixTransform(
      matrix.inverse(),
    );
  }
  function down(event: PointerEvent) {
    if (!editable || event.button !== 0 || !event.isPrimary) return;
    if (drag || vertexDrag || resizeDrag) return;
    const resize = (event.target as Element).closest("[data-resize-object-id]");
    if (resize) {
      if (onbeforeedit && !onbeforeedit()) {
        event.preventDefault();
        return;
      }
      const object = screen.objects.find(
        (o) => o.id === resize.getAttribute("data-resize-object-id"),
      );
      const handle = resize.getAttribute("data-resize-handle") as ResizeHandle;
      const start = point(event);
      if (
        !object ||
        object.locked ||
        object.visible === false ||
        !("width" in object) ||
        !start ||
        !resizeHandles.includes(handle)
      )
        return;
      event.preventDefault();
      (event.currentTarget as SVGSVGElement).setPointerCapture(event.pointerId);
      const original = {
        x: object.x,
        y: object.y,
        rotation: object.rotation,
        flipX: object.flipX,
        flipY: object.flipY,
        width: object.width,
        height: object.height,
      };
      interactionOwner = screen;
      resizeDrag = {
        id: object.id,
        handle,
        pointer: event.pointerId,
        start: { x: start.x, y: start.y },
        original,
        current: original,
      };
      return;
    }
    const handle = (event.target as Element).closest("[data-vertex-object-id]");
    if (handle) {
      if (onbeforeedit && !onbeforeedit()) {
        event.preventDefault();
        return;
      }
      const object = screen.objects.find(
        (o) => o.id === handle.getAttribute("data-vertex-object-id"),
      );
      const index = Number(handle.getAttribute("data-vertex-index"));
      const start = point(event);
      if (
        !object ||
        object.locked ||
        object.visible === false ||
        (object.shape.type !== "polyline" && object.shape.type !== "polygon") ||
        !start ||
        !object.shape.points[index] ||
        connectedVertex(object, index)
      )
        return;
      event.preventDefault();
      (event.currentTarget as SVGSVGElement).setPointerCapture(event.pointerId);
      const vertex = object.shape.points[index];
      // 多角形の頂点は、今の枠の左上を原点とする実寸で持つ。
      const original =
        "width" in object && object.shape.type === "polygon"
          ? { x: vertex.x * object.width, y: vertex.y * object.height }
          : { ...vertex };
      interactionOwner = screen;
      vertexDrag = {
        id: object.id,
        index,
        pointer: event.pointerId,
        start: { x: start.x, y: start.y },
        origin: { x: object.x, y: object.y },
        original,
        current: original,
      };
      return;
    }
    const id =
      (event.target as Element)
        .closest("[data-object-id]")
        ?.getAttribute("data-object-id") ?? null;
    const ids =
      onselect?.(id, event.shiftKey || event.ctrlKey || event.metaKey, true) ??
      (id ? [id] : []);
    const object = screen.objects.find((o) => o.id === id);
    const start = point(event);
    if (
      !object ||
      object.locked ||
      object.visible === false ||
      !start ||
      !ids.includes(object.id) ||
      screen.objects.some(
        (item) =>
          (item.locked || item.visible === false) && ids.includes(item.id),
      )
    )
      return;
    event.preventDefault();
    (event.currentTarget as SVGSVGElement).setPointerCapture(event.pointerId);
    interactionOwner = screen;
    drag = {
      ids: [...ids],
      anchor: { x: object.x, y: object.y },
      pointer: event.pointerId,
      startX: start.x,
      startY: start.y,
      dx: 0,
      dy: 0,
    };
  }
  function move(event: PointerEvent) {
    if (
      (drag || vertexDrag || resizeDrag) &&
      (!editable || interactionOwner !== screen)
    ) {
      cancelInteraction();
      return;
    }
    if (!editable) return;
    const p = point(event);
    if (!p) return;
    const step = snapEnabled && !event.altKey ? gridSize : null;
    if (resizeDrag && resizeDrag.pointer === event.pointerId) {
      resizeDrag = {
        ...resizeDrag,
        current:
          Math.hypot(p.x - resizeDrag.start.x, p.y - resizeDrag.start.y) <= 0.5
            ? resizeDrag.original
            : resizeRotated(
                resizeDrag.original,
                resizeDrag.handle,
                { x: p.x - resizeDrag.start.x, y: p.y - resizeDrag.start.y },
                step,
              ),
      };
    } else if (vertexDrag && vertexDrag.pointer === event.pointerId) {
      const delta = {
        x: p.x - vertexDrag.start.x,
        y: p.y - vertexDrag.start.y,
      };
      vertexDrag = {
        ...vertexDrag,
        current: (() => {
          const object = screen.objects.find(
            (object) => object.id === vertexDrag!.id,
          )!;
          if ("width" in object && object.shape.type === "polygon")
            return dragPolygonVertex(
              { ...object, shape: object.shape },
              vertexDrag!.index,
              delta,
              step,
            );
          if (object.shape.type !== "polyline") return vertexDrag!.original;
          return moveRotatedVertex(
            object as typeof object & { shape: typeof object.shape },
            vertexDrag!.index,
            delta,
            step,
          ).points[vertexDrag!.index];
        })(),
      };
      vertexSnap = snapFor(vertexDrag, delta, event.altKey);
    } else if (drag && drag.pointer === event.pointerId) {
      const delta = dragOffset(
        drag.anchor,
        { x: p.x - drag.startX, y: p.y - drag.startY },
        step,
      );
      drag = { ...drag, dx: delta.x, dy: delta.y };
    }
  }
  function up(event: PointerEvent) {
    move(event);
    if (resizeDrag && resizeDrag.pointer === event.pointerId) {
      const finished = resizeDrag;
      resizeDrag = null;
      interactionOwner = null;
      if (editable) onresize?.(finished.id, finished.current);
    } else if (vertexDrag && vertexDrag.pointer === event.pointerId) {
      const finished = vertexDrag;
      const snap = vertexSnap;
      vertexDrag = null;
      vertexSnap = null;
      interactionOwner = null;
      if (editable && snap && onvertexconnect)
        onvertexconnect(finished.id, snap.endpoint, snap.connection);
      else if (
        editable &&
        (finished.current.x !== finished.original.x ||
          finished.current.y !== finished.original.y)
      )
        onvertexmove?.(finished.id, finished.index, finished.current);
    } else if (drag && drag.pointer === event.pointerId) {
      const finished = drag;
      drag = null;
      interactionOwner = null;
      if (editable && (finished.dx !== 0 || finished.dy !== 0))
        onmove?.(finished.ids, finished.dx, finished.dy);
    }
  }
  /**
   * 線の端のドラッグで吸着する anchor（#306 E3）。画面直下の線の接続していない端だけ。
   * 距離はグリッドの丸めの前のポインタの位置で測り、Alt を押す間は吸着しない。
   * サイズ変更と同じ移動の閾値（0.5）を超えるまでは吸着しない。クリックだけ
   * （`up` が同じ座標で `move` を呼ぶ）では接続・座標・履歴を変えない。
   */
  function snapFor(
    current: NonNullable<typeof vertexDrag>,
    delta: Point,
    noSnap: boolean,
  ): ConnectionSnap | null {
    if (
      noSnap ||
      !onvertexconnect ||
      !("background" in screen) ||
      Math.hypot(delta.x, delta.y) <= 0.5
    )
      return null;
    const line = screen.objects.find((object) => object.id === current.id);
    if (!line || line.shape.type !== "polyline") return null;
    const endpoint = snappableEndpoint(screen, line, current.index);
    if (!endpoint) return null;
    const origin = objectToWorld(line as PolylineObject, current.original);
    return findConnectionSnap(
      screen.objects,
      line as PolylineObject,
      endpoint,
      { x: origin.x + delta.x, y: origin.y + delta.y },
      CONNECTION_SNAP_PX / viewScale,
    );
  }
  function position(object: ScreenObject) {
    return `translate(${object.x + (editable && !connectionPreviews && drag?.ids.includes(object.id) ? drag.dx : 0)} ${object.y + (editable && !connectionPreviews && drag?.ids.includes(object.id) ? drag.dy : 0)})`;
  }
  // A trend's "open history" button makes the screen a group, also when the
  // trend sits only inside an embedded screen whose trends open (#359 L5a).
  const opensTrend = $derived.by(() => {
    const visible = screen.objects.filter((object) => object.visible !== false);
    return visible.some(
      (object) =>
        object.shape.type === "trend" ||
        (embeddedTrendLinks &&
          object.shape.type === "screenView" &&
          !!screens
            .find(
              (row) =>
                object.shape.type === "screenView" &&
                row.id === object.shape.screenId,
            )
            ?.objects.some(
              (child) =>
                child.visible !== false && child.shape.type === "trend",
            )),
    );
  });
</script>

<svelte:window onkeydown={cancelKey} />
<svg
  bind:this={svgElement}
  data-blink-still={blinkStill ? "" : undefined}
  style:--canvas-accent={colors.selection}
  role={(onopentrend && !editable && opensTrend) ||
  screen.objects.some(
    (object) =>
      object.visible !== false &&
      (!!equipmentLink(object) ||
        !!navLink(object) ||
        (!editable && !!onnavigate && object.shape.type === "pageList") ||
        (!editable && object.shape.type === "eventList")),
  )
    ? "group"
    : "img"}
  aria-label={screen.name}
  viewBox={`0 0 ${screen.width} ${screen.height}`}
  preserveAspectRatio="xMidYMid meet"
  class:editable
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={cancelDrag}
  onlostpointercapture={cancelDrag}
>
  <title>{screen.name}</title>
  <ScreenBackground {screen} {images} />
  {#if editable && showGrid}
    <defs
      ><pattern
        id={gridId}
        width={gridSize}
        height={gridSize}
        patternUnits="userSpaceOnUse"
        ><circle
          cx={gridSize / 2}
          cy={gridSize / 2}
          r={0.65 / viewScale}
          fill={colors.grid}
          opacity="0.35"
        /></pattern
      ></defs
    >
    <rect
      data-grid="true"
      width={screen.width}
      height={screen.height}
      fill={`url(#${gridId})`}
      pointer-events="none"
    />
  {/if}
  {#each [...screen.objects]
    .filter((object) => object.visible !== false)
    .sort((a, b) => a.order - b.order) as object (object.id)}
    {@const visual = previewObject(object)}
    {@const linked = equipmentLink(object)}
    {@const nav = navLink(object)}
    {@const unavailable =
      "background" in screen
        ? resolveScreenStatePaint(object, screen.objects, readings).unavailable
        : undefined}
    {@const labelUnavailable =
      "background" in screen && isAreaShape(visual.shape) && visual.shape.label
        ? presentShapeLabel(visual.shape.label, readings, blinkStill)
            .unavailable
        : undefined}
    {@const description =
      (visual.shape.type === "text" ||
        (visual.shape.type === "symbol" && visual.shape.textValues) ||
        (isAreaShape(visual.shape) && visual.shape.label)) &&
      textDescriptions[object.id]
        ? textDescriptions[object.id]
        : undefined}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (tabindex は機器を関連付けた Symbol・画面切替ボタンの button role と同時にだけ付く) -->
    <g
      transform={position(visual)}
      pointer-events={editable && object.locked ? "none" : undefined}
      data-object-id={object.id}
      data-selected={editable && selectedIds.includes(object.id)
        ? "true"
        : undefined}
      data-equipment-link={linked?.id}
      data-nav-link={nav?.key}
      class:equipment-link={!!linked || !!nav}
      role={linked || nav ? "button" : undefined}
      tabindex={linked || nav ? 0 : undefined}
      aria-label={linked
        ? `${linked.code} ${linked.name}の読取詳細を開く`
        : nav?.label}
      onclick={linked
        ? (event) => openEquipment(linked.id, object.id, event)
        : nav
          ? (event) => navigate(nav.target, event)
          : undefined}
      onkeydown={linked || nav
        ? (event) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              if (linked) openEquipment(linked.id, object.id, event);
              else if (nav) navigate(nav.target, event);
            }
          }
        : undefined}
    >
      <!-- 機器を関連付けた Symbol では、機器の説明が先頭の行。省略した「配置ごとの文言」（#345）の全文は次の行に。 -->
      <!-- Text と、文字（label）付きの面の図形の説明（省略の全文）。文字は pointer-events: none なので当たり判定の側に置く。 -->
      <!-- 図形・線が bit の色を取得不能で出しているときの理由（#343）。文字の省略の全文があれば同じ <title> の次の行に並べる（<title> は先頭の 1 つしか出ない）。 -->
      <!-- 図形の中の文字の状態表示の取得不能（#598 S3）も次の行に。塗りと文字の両方なら「（塗り）」「（文字）」で 2 行に分ける。 -->
      {#if linked || description || unavailable || labelUnavailable}<title
          >{[
            linked && `${linked.code} ${linked.name}`,
            description,
            unavailable &&
              `取得不能${labelUnavailable ? "（塗り）" : ""}: ${unavailable.text}`,
            labelUnavailable &&
              `取得不能${unavailable ? "（文字）" : ""}: ${labelUnavailable}`,
          ]
            .filter(Boolean)
            .join("\n")}</title
        >{/if}
      <g
        transform={rotationTransform(visual)}
        data-object-rotation={visual.rotation}
        data-object-flip={isFlipped(visual)
          ? `${visual.flipX ? "x" : ""}${visual.flipY ? "y" : ""}`
          : undefined}
        opacity={compositedOpacity(visual)}
      >
        {#if "width" in visual && visual.shape.type === "screenView"}
          {@const source = screens.find(
            (s) =>
              visual.shape.type === "screenView" &&
              s.id === visual.shape.screenId,
          )}
          {#if source}<ScreenView
              {source}
              {screens}
              width={visual.width}
              height={visual.height}
              {symbols}
              {images}
              {readings}
              {equipmentContext}
              {trends}
              readless={blinkStill}
              tagout={editable ? undefined : tagout}
              onopentrend={!editable && embeddedTrendLinks && onopentrend
                ? (childId) => onopentrend(childId, source.id)
                : undefined}
              live={!editable && "background" in screen ? live : undefined}
              livePath={"background" in screen
                ? livePlacementPath(liveRegion, screen.id, object.id)
                : undefined}
            />{/if}
        {:else}
          <ObjectPainting
            onopentrend={!editable ? onopentrend : undefined}
            live={!editable && "background" in screen ? live : undefined}
            livePath={"background" in screen
              ? livePlacementPath(liveRegion, screen.id, object.id)
              : undefined}
            object={visual}
            currentScreenId={currentScreenId ??
              ("background" in screen ? screen.id : undefined)}
            {navHistory}
            {buzzerAvailable}
            {alarmListAvailable}
            preview={!editable}
            {screens}
            editing={editable}
            onnavigate={editable ? undefined : onnavigate}
            readless={blinkStill}
            hopPath={hops.get(object.id)}
            ownerDefinition={"background" in screen ? undefined : screen}
            screenObjects={"background" in screen ? screen.objects : undefined}
            {background}
            {symbols}
            {images}
            {readings}
            {equipmentContext}
            onsummary={(value) => {
              textDescriptions[object.id] = value;
            }}
            {trends}
          />
        {/if}
        {#if linked && "width" in visual && visual.shape.type === "polygon"}
          {@const outline = polygonPointsAttribute(
            polygonLocalPoints({ ...visual, shape: visual.shape }),
          )}
          <polygon
            class="equipment-hit"
            points={outline}
            fill="transparent"
            pointer-events="all"
          /><polygon
            points={outline}
            fill="none"
            stroke="transparent"
            stroke-width={polygonHitStrokeWidth(visual.shape)}
            stroke-linejoin="round"
            pointer-events="stroke"
          />
        {:else if linked}
          {@const hit = getLocalBounds(visual)}
          {@const press = pressTargets(visual, linked.id)}
          <rect
            class="equipment-hit"
            width={hit.width}
            height={hit.height}
            x={hit.x}
            y={hit.y}
            fill="transparent"
            pointer-events="all"
          />
          {#if press && "width" in visual}
            <PressWriteTargets
              object={visual}
              definition={press.definition}
              targets={press.targets}
              label={linked.code}
              blocked={() => pressTagBlock(shownTagout, linked.id)}
              marks={(target) =>
                pressMarks?.[
                  pressMarkKey(
                    { screenId: screen.id, objectId: object.id },
                    target.markKey ?? target.key,
                  )
                ]}
              onpress={(target, origin) =>
                onpresswrite?.(
                  {
                    equipmentId: linked.id,
                    slotName: target.slotName,
                    placement: { screenId: screen.id, objectId: object.id },
                    mark: pressMarkKey(
                      { screenId: screen.id, objectId: object.id },
                      target.markKey ?? target.key,
                    ),
                    buttonIndex: target.button?.index,
                  },
                  origin,
                )}
            />
          {/if}
        {/if}
        {#if !linked && "width" in visual && visual.shape.type === "table" && tableBatchable(visual)}
          {@const placement = { screenId: screen.id, objectId: object.id }}
          <TableBatchTargets
            shape={visual.shape}
            width={visual.width}
            height={visual.height}
            selected={tableSelections?.[tableSelectionKey(placement)] ?? []}
            code={equipmentCode}
            blocked={(equipmentId) => pressTagBlock(shownTagout, equipmentId)}
            onselect={(row) => ontableselect?.(placement, row)}
            onaction={(index, origin) =>
              ontableaction?.(placement, index, origin)}
          />
        {/if}
        {#if !linked && "width" in visual && visual.shape.type === "table"}
          {@const cells = tablePressTargets(visual)}
          {#if cells.length}
            <PressWriteTargets
              object={visual}
              targets={cells}
              blocked={(target) =>
                target.equipment
                  ? pressTagBlock(shownTagout, target.equipment.id)
                  : null}
              marks={(target) =>
                pressMarks?.[
                  pressMarkKey(
                    { screenId: screen.id, objectId: object.id },
                    target.key,
                  )
                ]}
              onpress={(target, origin) =>
                target.equipment &&
                onpresswrite?.(
                  {
                    equipmentId: target.equipment.id,
                    slotName: target.slotName,
                    placement: {
                      screenId: screen.id,
                      objectId: object.id,
                      cell: target.cell,
                    },
                    mark: pressMarkKey(
                      { screenId: screen.id, objectId: object.id },
                      target.key,
                    ),
                  },
                  origin,
                )}
            />
          {/if}
        {/if}
      </g>
      {#if editable}
        {@const bounds = getBounds(visual)}
        {#if visual.shape.type === "polyline"}
          <polyline
            transform={rotationTransform(visual)}
            points={visual.shape.points.map((p) => `${p.x},${p.y}`).join(" ")}
            fill="none"
            stroke="transparent"
            stroke-width={Math.max(12, visual.shape.strokeWidth + 8)}
          />
        {:else if "width" in visual && visual.shape.type === "polygon"}
          <!-- 多角形は形そのもので当たる。枠の空いた隅は下の配置へ通し、塗りも枠線もない形は輪郭の近くでつかめる。 -->
          {@const outline = polygonPointsAttribute(
            polygonLocalPoints({ ...visual, shape: visual.shape }),
          )}
          <polygon
            transform={rotationTransform(visual)}
            points={outline}
            fill="transparent"
            stroke="transparent"
            stroke-width={polygonHitStrokeWidth(visual.shape)}
            stroke-linejoin="round"
            pointer-events="all"
          />
        {:else}
          {@const hit = getLocalBounds(visual)}
          <rect
            transform={rotationTransform(visual)}
            width={hit.width}
            height={hit.height}
            x={hit.x}
            y={hit.y}
            fill="transparent"
          />{/if}
        {#if selectedIds.includes(object.id)}<rect
            x={bounds.x}
            y={bounds.y}
            width={bounds.width}
            height={bounds.height}
            fill="none"
            stroke="var(--canvas-accent)"
            stroke-width="2"
            vector-effect="non-scaling-stroke"
            pointer-events="none"
          />{/if}
      {/if}
    </g>
    <LineJunctionDots junctions={junctions.get(object.id)} />
  {/each}
  <!-- 取得不能の「!」の印（#343）は、後に描く線や分岐の点に隠れないよう、全部の配置の後に描く。 -->
  {#if "background" in screen}
    {#each [...screen.objects]
      .filter((object) => object.visible !== false)
      .sort((a, b) => a.order - b.order) as object (object.id)}
      {@const visual = previewObject(object)}
      <BoolColorBadge
        object={visual}
        {readings}
        transform={[position(visual), rotationTransform(visual)]
          .filter(Boolean)
          .join(" ")}
      />
    {/each}
  {/if}
  <!-- 札の印（#315 T4b）も、後に描く配置に隠れないよう全部の配置の後に描く。 -->
  {#if shownTagout}
    <TagMarks
      objects={screen.objects.map((object) => previewObject(object))}
      tagout={shownTagout}
    />
  {/if}
  {#if editable && selectedIds.length === 1}
    {@const object = screen.objects.find((o) => o.id === selectedIds[0])}
    {#if object && !object.locked && object.visible !== false && "width" in object && !drag}
      {@const visual = previewObject(object)}
      {#if "width" in visual}
        {#each resizeHandles as handle}
          {@const local = handlePoint(visual, handle)}
          {@const p = objectToWorld(visual, {
            x: local.x - visual.x,
            y: local.y - visual.y,
          })}
          <rect
            x={p.x - handleHalfSize}
            y={p.y - handleHalfSize}
            width={handleHalfSize * 2}
            height={handleHalfSize * 2}
            fill="var(--canvas-accent)"
            stroke={background}
            stroke-width="1.5"
            vector-effect="non-scaling-stroke"
            style:cursor={rotatedResizeCursor(handle, visual.rotation, visual)}
            class="resize-handle"
            role="button"
            tabindex="0"
            data-resize-object-id={object.id}
            data-resize-handle={handle}
            aria-label={`サイズ変更 ${handle}（方向キーで変更）`}
            onkeydown={(event) => resizeKey(event, object.id, visual, handle)}
          />
        {/each}
      {/if}
    {/if}
    {#if object && !object.locked && object.visible !== false && object.shape.type === "polyline"}
      {@const visual = previewObject(object)}
      {#if visual.shape.type === "polyline"}
        {#each visual.shape.points as p, index}
          {@const world = objectToWorld(
            visual as typeof visual & { shape: typeof visual.shape },
            p,
          )}
          <circle
            class="vertex"
            cx={world.x}
            cy={world.y}
            r={6 / viewScale}
            fill="var(--canvas-accent)"
            stroke={background}
            stroke-width="1.5"
            vector-effect="non-scaling-stroke"
            data-vertex-object-id={object.id}
            data-vertex-index={index}
            role="button"
            aria-disabled={connectedVertex(object, index)}
            tabindex={connectedVertex(object, index) ? -1 : 0}
            aria-label={`頂点 ${index + 1}${connectedVertex(object, index) ? "（接続中・移動するには接続を解除）" : "（方向キーで移動）"}`}
            onkeydown={(event) => vertexKey(event, object, index)}
          />
        {/each}
      {/if}
    {/if}
    {#if object && vertexSnap && vertexDrag?.id === object.id}
      <!-- #306 E3: 離すとつながる anchor。色は選択色、太さは表示の倍率によらない。
           辺の中央（at 無し）だけ今の大きさで強調し、ほかの位置は小さい輪（#313 P1）。 -->
      <circle
        class="connection-snap"
        cx={vertexSnap.point.x}
        cy={vertexSnap.point.y}
        r={(centeredSnap(vertexSnap) ? 10 : 6) / viewScale}
        fill="none"
        stroke="var(--canvas-accent)"
        stroke-width="2"
        vector-effect="non-scaling-stroke"
        pointer-events="none"
        data-snap-target-id={vertexSnap.connection.targetObjectId}
        data-snap-anchor={vertexSnap.connection.anchor}
        data-snap-at={vertexSnap.connection.at}
      />
    {/if}
    {#if object && !object.locked && object.visible !== false && "width" in object && object.shape.type === "polygon"}
      {@const visual = previewObject(object)}
      {#if "width" in visual && visual.shape.type === "polygon"}
        {@const layout = polygonLayout({ ...visual, shape: visual.shape })}
        {#each polygonLocalPoints( { ...visual, shape: visual.shape } ) as p, index}
          {@const world = objectToWorld(layout, p)}
          <!-- 枠の角のサイズ変更の四角が見えてつかめるよう、折れ線より小さい丸にする。 -->
          <circle
            class="vertex"
            cx={world.x}
            cy={world.y}
            r={4 / viewScale}
            fill={background}
            stroke="var(--canvas-accent)"
            stroke-width="2"
            vector-effect="non-scaling-stroke"
            data-vertex-object-id={object.id}
            data-vertex-index={index}
            role="button"
            tabindex="0"
            aria-label={`頂点 ${index + 1}（方向キーで移動）`}
            onkeydown={(event) => vertexKey(event, object, index)}
          />
        {/each}
      {/if}
    {/if}
  {/if}
</svg>

<style>
  .equipment-link {
    cursor: pointer;
  }
  .equipment-link:focus {
    outline: none;
  }
  .equipment-link:focus-visible .equipment-hit {
    stroke: var(--banto-primary, #2563eb);
    stroke-width: 3px;
    vector-effect: non-scaling-stroke;
  }
  .vertex {
    cursor: crosshair;
  }
  .vertex[aria-disabled="true"] {
    cursor: not-allowed;
  }
  .resize-handle:focus-visible,
  .vertex:focus-visible {
    outline: none;
    stroke: var(--canvas-accent);
    stroke-width: 3;
  }
  .editable {
    touch-action: none;
    cursor: move;
  }
  svg {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
