<script lang="ts">
  import FavoriteButton from "./FavoriteButton.svelte";
  import { Modal } from "@banto/ui";
  import ContextActions from "./ContextActions.svelte";
  import type { AddKind } from "../editor";
  import {
    isLogicFlowKind as isLogicKind,
    isPolygonPreset,
    polygonPresetIcon,
  } from "../polygon-presets";
  import type { SymbolDefinition } from "../project";
  import {
    BUILTIN_PARTS,
    builtinDefinition,
    type BuiltinTemplate,
  } from "../builtin-symbols";
  import SymbolThumbnail from "./SymbolThumbnail.svelte";
  import { PALETTE_MIME, type PalettePart } from "./palette-drag";
  import {
    getPaletteView,
    setPaletteView,
    type PaletteView,
  } from "../banto/setup";
  let {
    images,
    definitions,
    allowSymbols = true,
    hasAlarmDefinitions = false,
    onadd,
    onbuiltin,
    onplace,
    onstartdrag,
    onenddrag,
    contextKey,
    onedit,
    onduplicate,
    isFavorite,
    ontoggleFavorite,
    positionPlacement,
    isArmed,
    onarm,
    onimmediate,
  }: {
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    definitions: SymbolDefinition[];
    allowSymbols?: boolean;
    /** 警報の小札は Project に警報の定義があるときだけ置ける。 */
    hasAlarmDefinitions?: boolean;
    onadd: (kind: AddKind) => void;
    onbuiltin: (template: BuiltinTemplate) => void;
    onplace: (id: string) => void;
    onstartdrag: (part: PalettePart) => string | null;
    onenddrag: () => void;
    contextKey: string;
    onedit: (id: string) => void;
    onduplicate: (id: string) => void;
    isFavorite: (part: PalettePart) => boolean;
    ontoggleFavorite: (part: PalettePart) => void;
    positionPlacement: boolean;
    isArmed: (part: PalettePart) => boolean;
    onarm: (part: PalettePart) => void;
    onimmediate: (part: PalettePart) => void;
  } = $props();
  let search = $state("");
  const alarmBadgeReasonId = $props.id();
  let info = $state<{
    name: string;
    category: string;
    description: string;
    definition?: SymbolDefinition;
  } | null>(null);
  $effect(() => {
    contextKey;
    info = null;
  });

  let view = $state(getPaletteView());
  const menuKey = $derived(`${contextKey}:${allowSymbols}:${search}:${view}`);
  function changeView(next: PaletteView) {
    view = next;
    void setPaletteView(next);
  }
  function startDrag(event: DragEvent, part: PalettePart) {
    const token = onstartdrag(part);
    if (!event.dataTransfer || !token) {
      event.preventDefault();
      return;
    }
    event.dataTransfer.effectAllowed = "copy";
    event.dataTransfer.setData(PALETTE_MIME, token);
  }
  type Category = "basic" | "logic" | "symbols" | "objects";
  let expanded = $state<Record<Category, boolean>>({
    basic: true,
    logic: true,
    symbols: true,
    objects: true,
  });
  const searching = $derived(search.trim().length > 0);
  const categories = [
    { id: "basic", label: "基本図形" },
    { id: "logic", label: "論理・フロー" },
    { id: "symbols", label: "シンボル" },
    { id: "objects", label: "オブジェクト（監視部品）" },
  ] as const;
  const basics: {
    kind: AddKind;
    label: string;
    keywords: string;
    description: string;
  }[] = [
    {
      kind: "rectangle",
      label: "Rectangle を追加",
      keywords: "矩形 四角 rectangle",
      description:
        "矩形を描画します。位置・サイズ・色をプロパティで設定できます。",
    },
    {
      kind: "ellipse",
      label: "Ellipse を追加",
      keywords: "楕円 円 ellipse",
      description:
        "円や楕円を描画します。位置・サイズ・色をプロパティで設定できます。",
    },
    {
      kind: "polygon",
      label: "多角形を追加",
      keywords: "多角形 三角形 台形 ひし形 polygon",
      description:
        "直線の辺の塗りつぶした多角形を描画します。初期形は三角形です。位置・サイズ・色をプロパティで設定できます。",
    },
    {
      kind: "trapezoid",
      label: "台形を追加",
      keywords: "多角形 台形 ホッパー シュート polygon trapezoid",
      description:
        "上が広い台形の多角形を描画します。ホッパーやシュートの胴に使えます。頂点はプロパティや画面の上で動かせます。",
    },
    {
      kind: "diamond",
      label: "ひし形を追加",
      keywords: "多角形 ひし形 菱形 分岐 polygon diamond",
      description:
        "ひし形の多角形を描画します。フロー図の分岐に使えます。頂点はプロパティや画面の上で動かせます。",
    },
    {
      kind: "arrowTag",
      label: "行き先の札を追加",
      keywords: "多角形 札 行き先 五角形 矢印 polygon tag",
      description:
        "右側が矢じり形の五角形の札を描画します。配管の行き先の表示に使えます。頂点はプロパティや画面の上で動かせます。",
    },
    {
      kind: "manualBox",
      label: "手入力の箱を追加",
      keywords: "多角形 手入力 箱 フロー図 工程 polygon manual",
      description:
        "上辺が右上がりの四角形の多角形を描画します。フロー図の手入力の工程に使えます。文字は Inspector の「文字」で入れられます。",
    },
    {
      kind: "terminal",
      label: "端子を追加",
      keywords: "端子 開始 終了 角丸 フロー図 矩形 terminal rounded",
      description:
        "端が半円の角丸の矩形を描画します。フロー図の開始・終了に使えます。文字と角の丸みは Inspector で変えられます。",
    },
    {
      kind: "processBox",
      label: "両脇に縦線の箱を追加",
      keywords: "工程 箱 定義済み 処理 縦線 フロー図 矩形 process",
      description:
        "両脇に縦線のある矩形を描画します。フロー図の定義済みの処理に使えます。文字と縦線の位置は Inspector で変えられます。",
    },
    {
      kind: "logicAnd",
      label: "AND を追加",
      keywords: "論理 論理図 AND 論理積 ゲート インターロック logic gate",
      description:
        "論理図の AND 記号（左が直線、右が半円の多角形）を描画します。入力・出力の線は辺の上の接続点へつなぎます。頂点・文字・色はプロパティで変えられます。",
    },
    {
      kind: "logicOr",
      label: "OR を追加",
      keywords: "論理 論理図 OR 論理和 ゲート インターロック logic gate",
      description:
        "論理図の OR 記号（左が凹み、右が尖る多角形）を描画します。入力・出力の線は辺の上の接続点へつなぎます。頂点・文字・色はプロパティで変えられます。",
    },
    {
      kind: "logicNot",
      label: "NOT を追加",
      keywords: "論理 論理図 NOT 否定 反転 インバータ ゲート logic gate",
      description:
        "論理図の NOT 記号（右向きの三角形の多角形）を描画します。文字 NOT を初期値として持ちます。頂点・文字・色はプロパティで変えられます。",
    },
    {
      kind: "logicSetReset",
      label: "SET／RESET を追加",
      keywords:
        "論理 論理図 SET RESET SR セット リセット 自己保持 フリップフロップ logic",
      description:
        "論理図の SET／RESET 記号（文字 S・R つきの矩形）を描画します。入力の線は、左辺の上下（25%・75% など）へドラッグして別々につなげます。文字は Inspector の「文字」で変えられます。",
    },
    {
      kind: "logicTimer",
      label: "タイマを追加",
      keywords: "論理 論理図 タイマ TON TOF 遅延 timer logic",
      description:
        "論理図のタイマ記号（文字 T つきの矩形）を描画します。設定値と現在値は、中や脇に数値の Text を置いてタグを結びます。",
    },
    {
      kind: "text",
      label: "Text を追加",
      keywords: "文字 テキスト text",
      description:
        "文字を表示します。画面上の Text は読み取り専用の数値タグの割り当てにも使えます。",
    },
    {
      kind: "line",
      label: "線を追加",
      keywords: "線 line",
      description: "線を描画します。頂点・線幅・色・終点の矢印を設定できます。",
    },
    {
      kind: "pipe",
      label: "配管を追加",
      keywords: "配管 pipe",
      description:
        "配管を配置します。折れ線の頂点を編集して経路を変更できます。",
    },
    {
      kind: "level",
      label: "液位を追加",
      keywords: "液位 レベル 槽 バー level",
      description:
        "数値に比例して塗る液位を配置します。下限・上限・向き・地の色を設定し、タグか number slot を表示します。",
    },
    {
      kind: "table",
      label: "表を追加",
      keywords: "表 テーブル 工程表 一覧 セル table grid",
      description:
        "固定の文字のセルを持つ表を配置します。セルの文字・塗り・文字色はタブ区切りで入力し、表計算ソフトから貼り付けられます。",
    },
    {
      kind: "clock",
      label: "時計を追加",
      keywords: "時計 日時 日付 時刻 クロック 現在時刻 clock date time",
      description:
        "端末の現在の日付・時刻を出す文字を配置します。書式（日付・時刻・日付と時刻）と秒の有無を選び、1秒ごとに更新します。",
    },
    {
      kind: "switch",
      label: "切替スイッチを追加",
      keywords: "切替 スイッチ モード 選択 ボタン 書込 switch toggle mode",
      description:
        "機器の slot の操作のボタン（write.buttons）を並べ、今の値のボタンを点けます。Symbol 定義の中だけに置け、bool か state の slot を指します。",
    },
    {
      kind: "navButton",
      label: "画面切替ボタンを追加",
      keywords: "画面切替 ボタン 遷移 ナビ メニュー navigation button",
      description:
        "プレビューで押すと行き先の画面へ移るボタンを配置します。画面の直下にだけ置けます。",
    },
    {
      kind: "pageList",
      label: "画面の一覧を追加",
      keywords:
        "画面 一覧 ページ 遷移 ナビ メニュー ひな形 navigation page list",
      description:
        "選んだ画面へ移るボタンを並べます。ひな形の画面を選ぶと、表の行のページがすべて並びます。画面の直下にだけ置けます。",
    },
    {
      kind: "alarmBadge",
      label: "警報の小札を追加",
      keywords: "警報 アラーム 小札 バッジ ランプ HH LL alarm badge",
      description:
        "警報の定義の1つの限界（HH・H・L・LL）か bit の警報の状態を色と枠で示す小札を配置します。画面の直下にだけ置け、Project に警報の定義があるときに使えます。",
    },
    {
      kind: "alarmBanner",
      label: "最新の警報の帯を追加",
      keywords: "警報 アラーム 帯 最新 バナー 件数 alarm banner",
      description:
        "監視中の警報から未確認・重要度・新しい順で1件を選び、時刻・名前・メッセージと件数を出す帯を配置します。警報が動いていない・監視できていないときは理由を出します。画面の直下にだけ置けます。",
    },
    {
      kind: "eventList",
      label: "警報の一覧を追加",
      keywords:
        "警報 アラーム 一覧 リスト サマリ 履歴 ヒストリ 操作 イベント 表 alarm summary history operation event list",
      description:
        "今出ている警報・警報の履歴・操作履歴のどれかを、窓と同じ表で出します。どれを出すかは、置いた後に Inspector の「出すもの」で選びます。枠に入らない行は中をスクロールして見ます。画面の直下にだけ置け、1つの画面に8個まで置けます。",
    },
    {
      kind: "trend",
      label: "トレンドを追加",
      keywords: "トレンド グラフ 履歴 記録 ペン 折れ線 trend chart history",
      description:
        "記録した値のグラフを配置します。最初のトレンド定義を指して置き、どの定義を出すかは Inspector で選びます。定義が無ければ、作成の窓を開きます。画面の直下にだけ置けます。",
    },
  ];
  /** 置けない部品の理由。無ければ置ける。 */
  function unavailableReason(kind: AddKind): string | undefined {
    return kind === "alarmBadge" && !hasAlarmDefinitions
      ? "警報の定義がありません。プロジェクトの警報の設定で定義を追加してください。"
      : undefined;
  }
  const equipment = BUILTIN_PARTS.map((part) => ({
    template: part.template,
    name: part.name,
    label: `${part.name}を追加`,
    keywords: `${part.name} ${part.keywords}`,
  }));
  function matches(value: string) {
    return value
      .normalize("NFKC")
      .toLocaleLowerCase()
      .includes(search.trim().normalize("NFKC").toLocaleLowerCase());
  }
  const basicResults = $derived(
    basics.filter(
      (p) =>
        (p.kind !== "switch" || !allowSymbols) &&
        (allowSymbols ||
          (p.kind !== "navButton" &&
            p.kind !== "pageList" &&
            p.kind !== "alarmBadge" &&
            p.kind !== "alarmBanner" &&
            p.kind !== "eventList" &&
            p.kind !== "trend")) &&
        matches(p.label + " " + p.keywords),
    ),
  );
  const builtinResults = $derived(
    allowSymbols
      ? equipment.filter((p) => matches(p.label + " " + p.keywords))
      : [],
  );
  const definitionResults = $derived(
    allowSymbols ? definitions.filter((d) => matches(d.name)) : [],
  );
  const logicResults = $derived(
    basicResults.filter((part) => isLogicKind(part.kind)),
  );
  const primitiveResults = $derived(
    basicResults.filter(
      (part) =>
        !isLogicKind(part.kind) &&
        part.kind !== "text" &&
        part.kind !== "table" &&
        part.kind !== "clock" &&
        part.kind !== "switch" &&
        part.kind !== "navButton" &&
        part.kind !== "pageList" &&
        part.kind !== "alarmBadge" &&
        part.kind !== "alarmBanner" &&
        part.kind !== "eventList" &&
        part.kind !== "trend",
    ),
  );
  const objectResults = $derived(
    basicResults.filter(
      (part) =>
        part.kind === "text" ||
        part.kind === "table" ||
        part.kind === "clock" ||
        part.kind === "switch" ||
        part.kind === "navButton" ||
        part.kind === "pageList" ||
        part.kind === "alarmBadge" ||
        part.kind === "alarmBanner" ||
        part.kind === "eventList" ||
        part.kind === "trend",
    ),
  );
  function categoryCount(category: Category): number {
    return category === "basic"
      ? primitiveResults.length
      : category === "logic"
        ? logicResults.length
        : category === "symbols"
          ? builtinResults.length + definitionResults.length
          : objectResults.length;
  }
  const count = $derived(
    basicResults.length + builtinResults.length + definitionResults.length,
  );
</script>

<section aria-label="部品パレット" class:names={view === "names"}>
  <h2 class="sr-only">部品を追加</h2>
  <div class="search-tools">
    <label class="search banto-field banto-field--stacked"
      ><span class="sr-only">部品を検索</span><input
        class="banto-field-control"
        type="search"
        bind:value={search}
        placeholder="部品を検索"
      /></label
    >
    <div class="view-toggle" role="group" aria-label="部品の表示形式">
      <button
        aria-label="アイコン一覧"
        title="アイコン一覧"
        aria-pressed={view === "icons"}
        onclick={() => changeView("icons")}
        ><span aria-hidden="true">▦</span></button
      >
      <button
        aria-label="名称一覧"
        title="名称一覧"
        aria-pressed={view === "names"}
        onclick={() => changeView("names")}
        ><span aria-hidden="true">☰</span></button
      >
    </div>
  </div>
  <p class="results sr-only" role="status">
    {count} 件{!allowSymbols ? " · 定義内は基本図形のみ" : ""}
  </p>
  {#each categories as category}
    {#if (category.id !== "symbols" || allowSymbols) && (!searching || categoryCount(category.id) > 0)}
      <section class="category" aria-label={category.label}>
        <ContextActions
          label={category.label}
          contextKey={menuKey}
          items={[
            {
              label: "この分類を展開",
              disabled: searching || expanded[category.id],
              run: () => (expanded[category.id] = true),
            },
            {
              label: "この分類を折りたたむ",
              disabled: searching || !expanded[category.id],
              run: () => (expanded[category.id] = false),
            },
            {
              label: "すべての分類を展開",
              disabled: searching,
              run: () =>
                (expanded = {
                  basic: true,
                  logic: true,
                  symbols: true,
                  objects: true,
                }),
            },
            {
              label: "すべての分類を折りたたむ",
              disabled: searching,
              run: () =>
                (expanded = {
                  basic: false,
                  logic: false,
                  symbols: false,
                  objects: false,
                }),
            },
          ]}
        >
          <h3>
            <button
              class="category-heading"
              aria-expanded={searching || expanded[category.id]}
              aria-controls={`palette-${category.id}`}
              disabled={searching}
              title={searching
                ? "検索中は一致する分類を展開します。検索解除で元の開閉状態に戻ります。"
                : undefined}
              onclick={() => (expanded[category.id] = !expanded[category.id])}
            >
              <span aria-hidden="true"
                >{searching || expanded[category.id] ? "▾" : "▸"}</span
              >
              <span>{category.label}</span><small
                >{categoryCount(category.id)} 件</small
              >
            </button>
          </h3>
        </ContextActions>
        <div
          id={`palette-${category.id}`}
          hidden={!searching && !expanded[category.id]}
        >
          {#if category.id === "symbols"}
            <div class="cards">
              {#each builtinResults as part}
                <ContextActions
                  label={`${part.name}（組込）`}
                  contextKey={menuKey}
                  items={[
                    {
                      label: "現在の画面へ配置",
                      run: () =>
                        onimmediate({
                          type: "builtin",
                          template: part.template,
                        }),
                    },
                    {
                      label: "クリック位置へ連続配置",
                      run: () =>
                        onarm({ type: "builtin", template: part.template }),
                    },
                    {
                      label: "部品情報",
                      run: () =>
                        (info = {
                          name: part.name,
                          category: "組込シンボル",
                          description:
                            "組込テンプレートから Project の共有定義と配置を追加します。テンプレート自体は変更しません。",
                          definition: builtinDefinition(part.template),
                        }),
                    },
                  ]}
                >
                  <button
                    class="part"
                    aria-label={part.label}
                    aria-pressed={positionPlacement
                      ? isArmed({ type: "builtin", template: part.template })
                      : undefined}
                    title={positionPlacement
                      ? "クリックして部品を選び、キャンバスで連続配置"
                      : part.label}
                    draggable="true"
                    ondragstart={(event) =>
                      startDrag(event, {
                        type: "builtin",
                        template: part.template,
                      })}
                    ondragend={onenddrag}
                    onclick={() => onbuiltin(part.template)}
                  >
                    <SymbolThumbnail
                      {images}
                      definition={builtinDefinition(part.template)}
                    />
                    <span class:sr-only={view === "icons"}>{part.label}</span>
                  </button>
                  <FavoriteButton
                    active={isFavorite({
                      type: "builtin",
                      template: part.template,
                    })}
                    label={part.name}
                    ontoggle={() =>
                      ontoggleFavorite({
                        type: "builtin",
                        template: part.template,
                      })}
                  />
                </ContextActions>
              {/each}
            </div>
            {#if definitionResults.length}
              <h3>Project の共有定義</h3>
              <div class="cards">
                {#each definitionResults as definition (definition.id)}
                  <ContextActions
                    label={`${definition.name}（共有定義）`}
                    contextKey={menuKey}
                    items={[
                      {
                        label: "現在の画面へ配置",
                        run: () =>
                          onimmediate({
                            type: "symbol",
                            symbolId: definition.id,
                          }),
                      },
                      {
                        label: "クリック位置へ連続配置",
                        run: () =>
                          onarm({ type: "symbol", symbolId: definition.id }),
                      },
                      {
                        label: "共有定義を編集（すべての参照配置に反映）",
                        run: () => onedit(definition.id),
                      },
                      {
                        label: "共有定義を複製",
                        disabled: definitions.length >= 100,
                        run: () => onduplicate(definition.id),
                      },
                      {
                        label: "部品情報",
                        run: () =>
                          (info = {
                            name: definition.name,
                            category: "Project の共有定義",
                            description:
                              "配置はこの定義を共有します。定義の複製では既存配置の参照先は変わりません。",
                            definition,
                          }),
                      },
                    ]}
                  >
                    <button
                      class="part"
                      aria-label={`${definition.name} を配置`}
                      aria-pressed={positionPlacement
                        ? isArmed({ type: "symbol", symbolId: definition.id })
                        : undefined}
                      title={positionPlacement
                        ? "クリックして部品を選び、キャンバスで連続配置"
                        : definition.name}
                      draggable="true"
                      ondragstart={(event) =>
                        startDrag(event, {
                          type: "symbol",
                          symbolId: definition.id,
                        })}
                      ondragend={onenddrag}
                      onclick={() => onplace(definition.id)}
                    >
                      <SymbolThumbnail {images} {definition} /><span
                        class:sr-only={view === "icons"}>{definition.name}</span
                      ><small class="sr-only">配置を追加</small>
                    </button>
                    <FavoriteButton
                      active={isFavorite({
                        type: "symbol",
                        symbolId: definition.id,
                      })}
                      label={`共有定義：${definition.name}`}
                      ontoggle={() =>
                        ontoggleFavorite({
                          type: "symbol",
                          symbolId: definition.id,
                        })}
                    />
                  </ContextActions>
                {/each}
              </div>
            {/if}
          {:else}
            <div class="cards">
              {#each category.id === "basic" ? primitiveResults : category.id === "logic" ? logicResults : objectResults as part}
                <ContextActions
                  label={part.label.replace(/を追加$/, "").trim()}
                  contextKey={menuKey}
                  items={[
                    {
                      label: "現在の画面へ配置",
                      disabled: !!unavailableReason(part.kind),
                      run: () =>
                        onimmediate({ type: "basic", kind: part.kind }),
                    },
                    {
                      label: "クリック位置へ連続配置",
                      disabled: !!unavailableReason(part.kind),
                      run: () => onarm({ type: "basic", kind: part.kind }),
                    },
                    {
                      label: "部品情報",
                      run: () =>
                        (info = {
                          name: part.label.replace(/を追加$/, "").trim(),
                          category: category.label,
                          description: part.description,
                        }),
                    },
                  ]}
                >
                  <button
                    class="part"
                    aria-label={part.label}
                    aria-pressed={positionPlacement
                      ? isArmed({ type: "basic", kind: part.kind })
                      : undefined}
                    title={unavailableReason(part.kind) ??
                      (positionPlacement
                        ? "クリックして部品を選び、キャンバスで連続配置"
                        : part.label)}
                    disabled={!!unavailableReason(part.kind)}
                    aria-describedby={unavailableReason(part.kind)
                      ? alarmBadgeReasonId
                      : undefined}
                    draggable={unavailableReason(part.kind) ? "false" : "true"}
                    ondragstart={(event) =>
                      startDrag(event, { type: "basic", kind: part.kind })}
                    ondragend={onenddrag}
                    onclick={() => onadd(part.kind)}
                  >
                    <svg aria-hidden="true" viewBox="0 0 60 40">
                      {#if part.kind === "rectangle"}<rect
                          x="10"
                          y="6"
                          width="40"
                          height="28"
                          rx="2"
                        />
                      {:else if part.kind === "terminal"}<rect
                          x="8"
                          y="11"
                          width="44"
                          height="18"
                          rx="9"
                        />
                      {:else if part.kind === "processBox"}<path
                          d="M8 9H52V31H8ZM15 9V31M45 9V31"
                        />
                      {:else if part.kind === "ellipse"}<ellipse
                          cx="30"
                          cy="20"
                          rx="22"
                          ry="14"
                        />
                      {:else if part.kind === "logicSetReset" || part.kind === "logicTimer"}<rect
                          x="14"
                          y="6"
                          width="32"
                          height="28"
                        /><text
                          x="30"
                          y="25"
                          text-anchor="middle"
                          stroke="none"
                          fill="currentColor"
                          font-size="16"
                          >{part.kind === "logicTimer" ? "T" : "SR"}</text
                        >
                      {:else if isPolygonPreset(part.kind)}<polygon
                          points={polygonPresetIcon(part.kind, {
                            x: 8,
                            y: 6,
                            width: 44,
                            height: 28,
                          })}
                        />
                      {:else if part.kind === "text"}<text
                          x="21"
                          y="31"
                          stroke="none"
                          fill="currentColor"
                          font-size="30">A</text
                        >
                      {:else if part.kind === "line"}<path d="M8 32L52 8" />
                      {:else if part.kind === "level"}<rect
                          x="22"
                          y="4"
                          width="16"
                          height="32"
                        /><rect
                          x="22"
                          y="20"
                          width="16"
                          height="16"
                          fill="currentColor"
                        />
                      {:else if part.kind === "table"}<path
                          d="M10 6h40v28H10zM10 15h40M10 25h40M24 6v28M37 6v28"
                        />
                      {:else if part.kind === "clock"}<circle
                          cx="30"
                          cy="20"
                          r="14"
                        /><path d="M30 11v9l6 4" />
                      {:else if part.kind === "switch"}<rect
                          x="6"
                          y="12"
                          width="48"
                          height="16"
                          rx="2"
                        /><rect
                          x="8"
                          y="14"
                          width="22"
                          height="12"
                          fill="currentColor"
                        /><path d="M30 12v16" />
                      {:else if part.kind === "navButton"}<rect
                          x="6"
                          y="10"
                          width="48"
                          height="20"
                          rx="6"
                        /><path d="M22 20h16M33 15l5 5-5 5" />
                      {:else if part.kind === "pageList"}<path
                          d="M6 8h22v10H6zM32 8h22v10H32zM6 22h22v10H6zM32 22h22v10H32z"
                        />
                      {:else if part.kind === "alarmBadge"}<rect
                          x="12"
                          y="10"
                          width="36"
                          height="20"
                          rx="3"
                        /><rect x="16" y="14" width="28" height="12" rx="2" />
                      {:else if part.kind === "alarmBanner"}<rect
                          x="6"
                          y="13"
                          width="48"
                          height="14"
                          rx="2"
                        /><path d="M11 20h22M40 20h9" />
                      {:else if part.kind === "eventList"}<rect
                          x="6"
                          y="6"
                          width="48"
                          height="28"
                          rx="2"
                        /><path d="M6 14h48M12 21h36M12 28h36" />
                      {:else if part.kind === "trend"}<path
                          d="M8 6v28h46M13 27l10-10 9 7 9-14 10 7"
                        />
                      {:else}<path d="M8 8H30V32H52" stroke-width="5" />{/if}
                    </svg>
                    <span class:sr-only={view === "icons"}>{part.label}</span>
                  </button>
                  <FavoriteButton
                    active={isFavorite({ type: "basic", kind: part.kind })}
                    label={part.label.replace(/を追加$/, "").trim()}
                    ontoggle={() =>
                      ontoggleFavorite({ type: "basic", kind: part.kind })}
                  />
                </ContextActions>
              {/each}
            </div>
            {#if category.id === "objects" && objectResults.some( (part) => unavailableReason(part.kind) )}<p
                id={alarmBadgeReasonId}
                class="part-note"
              >
                警報の小札: {unavailableReason("alarmBadge")}
              </p>{/if}
          {/if}
        </div>
      </section>
    {/if}
  {/each}
  {#if count === 0}<p>
      一致する部品がありません。名前や種類を変えて検索してください。
    </p>{/if}
  {#if search}<button class="clear" onclick={() => (search = "")}
      >検索をクリア</button
    >{/if}
</section>
<Modal open={info !== null} title="部品情報" onclose={() => (info = null)}>
  {#if info}
    <h2>{info.name}</h2>
    <p>{info.category}</p>
    <p>{info.description}</p>
    {#if info.definition}<p>
        定義サイズ: {info.definition.width} × {info.definition.height} · {info
          .definition.objects.length} 図形
      </p>{/if}
  {/if}
</Modal>

<style>
  .part:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .part-note {
    margin: 4px 0 0;
    font-size: 12px;
    color: var(--banto-text-muted);
  }
  .search-tools {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .search-tools .search {
    flex: 1;
    min-width: 0;
  }
  .view-toggle {
    display: flex;
    gap: 2px;
  }
  .view-toggle button {
    width: 28px;
    min-height: 30px;
    height: 30px;
    padding: 2px;
    font-size: 18px;
  }
  .view-toggle button[aria-pressed="true"] {
    color: var(--banto-primary);
    border-color: var(--banto-primary);
  }
  .names .cards {
    grid-template-columns: minmax(0, 1fr);
  }
  .names .part {
    height: auto;
    min-height: 36px;
    padding: 6px;
    flex-direction: row;
    justify-content: flex-start;
    text-align: left;
    padding-right: 20px;
  }
  .names .cards :global(svg) {
    width: 32px;
    height: 28px;
    flex-shrink: 0;
  }
  h2 {
    font-size: 15px;
    margin: 0;
  }
  .category {
    margin-top: 12px;
  }
  .category-heading {
    width: 100%;
    min-height: 34px;
    padding: 7px 4px;
    border: 0;
    border-bottom: 1px solid var(--banto-border);
    border-radius: 0;
    flex-direction: row;
    justify-content: flex-start;
    text-align: left;
    background: transparent;
    font-weight: 600;
  }
  .category-heading small {
    margin-left: auto;
    white-space: nowrap;
  }
  .category-heading:disabled {
    cursor: default;
  }
  .category h3 {
    margin: 0 0 8px;
  }
  [hidden] {
    display: none;
  }
  h3 {
    font-size: 12px;
    color: var(--banto-text-muted);
    margin: 16px 0 8px;
  }
  .search {
    display: grid;
    gap: 6px;
    margin-top: 0;
    font-size: 12px;
    color: var(--banto-text-muted);
  }
  input {
    width: 100%;
    min-width: 0;
    padding: 8px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  .results,
  p {
    font-size: 12px;
    line-height: 1.6;
    color: var(--banto-text-muted);
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(40px, 1fr));
    gap: 4px;
  }
  .part {
    width: 100%;
    min-height: 44px;
    height: 44px;
    padding: 4px;
    border-color: transparent;
    border-radius: 3px;
    background: transparent;
    cursor: grab;
  }
  .part[aria-pressed="true"] {
    background: var(--studio-selection, var(--banto-surface-hover));
    border-color: var(--banto-primary);
  }
  .part:hover {
    background: var(--banto-surface-hover);
  }
  .cards :global(svg) {
    width: 100%;
    height: 34px;
  }
  /* アイコン表示: お気に入りの★と「⋮」は、図柄に重ねず下の段に並べる。 */
  :not(.names) > .category .cards .part {
    height: 62px;
    padding-bottom: 22px;
  }
  :not(.names) > .category .cards :global(.favorite-star),
  :not(.names) > .category .cards :global(.more) {
    top: auto;
    bottom: 1px;
    /* 最小の幅（40）のカードでも、2 つが重ならない。 */
    width: min(20px, calc(50% - 1px));
    min-height: 0;
    height: 20px;
    border: 0;
    background: transparent;
    line-height: 1;
  }
  :not(.names) > .category .cards :global(.favorite-star) {
    right: auto;
    left: 1px;
  }
  :not(.names) > .category .cards :global(.more) {
    right: 1px;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
    border: 0;
  }
  button {
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 10px 6px;
    min-height: 80px;
    font: inherit;
    font-size: 12px;
    color: var(--banto-text);
    background: var(--banto-surface);
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    cursor: pointer;
  }
  button:hover {
    border-color: var(--banto-primary);
  }
  button:focus-visible,
  input:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  span {
    max-width: 100%;
    overflow-wrap: anywhere;
  }
  small {
    color: var(--banto-text-muted);
    font-size: 10px;
  }
  svg {
    width: 48px;
    height: 40px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    pointer-events: none;
  }
  .clear {
    min-height: 32px;
    width: 100%;
    margin-top: 8px;
  }
</style>
