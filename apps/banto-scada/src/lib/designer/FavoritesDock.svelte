<script lang="ts">
  import { tick } from "svelte";
  import { isPolygonPreset, polygonPresetIcon } from "../polygon-presets";
  import type { FavoriteItem } from "./favorites";
  import type { PalettePart } from "./palette-drag";
  import { PALETTE_MIME } from "./palette-drag";
  import ContextActions from "./ContextActions.svelte";
  import SymbolThumbnail from "./SymbolThumbnail.svelte";
  import { builtinDefinition } from "../builtin-symbols";
  let {
    images,
    items,
    contextKey,
    onplace,
    onremove,
    onbrowse,
    onstartdrag,
    onenddrag,
    positionPlacement,
    isArmed,
    onarm,
    onimmediate,
  }: {
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    items: FavoriteItem[];
    contextKey: string;
    onplace: (part: PalettePart) => void;
    onremove: (part: PalettePart) => void;
    onbrowse: () => void;
    onstartdrag: (part: PalettePart) => string | null;
    onenddrag: () => void;
    positionPlacement: boolean;
    isArmed: (part: PalettePart) => boolean;
    onarm: (part: PalettePart) => void;
    onimmediate: (part: PalettePart) => void;
  } = $props();
  let root = $state<HTMLElement>();
  async function remove(part: PalettePart) {
    onremove(part);
    await tick();
    root
      ?.querySelector<HTMLButtonElement>(".dock-part, .browse")
      ?.focus({ preventScroll: true });
  }
  function drag(event: DragEvent, part: PalettePart) {
    const token = onstartdrag(part);
    if (!token || !event.dataTransfer) {
      event.preventDefault();
      return;
    }
    event.dataTransfer.effectAllowed = "copy";
    event.dataTransfer.setData(PALETTE_MIME, token);
  }
</script>

<section class="favorites-dock" aria-label="お気に入り部品" bind:this={root}>
  <div class="dock-items">
    {#each items as item (item.key)}
      <ContextActions
        label={`お気に入り：${item.label}`}
        {contextKey}
        items={[
          { label: "現在の画面へ配置", run: () => onimmediate(item.part) },
          { label: "クリック位置へ連続配置", run: () => onarm(item.part) },
          { label: "お気に入りから外す", run: () => remove(item.part) },
        ]}
      >
        <button
          class="dock-part"
          aria-label={`お気に入り：${item.label}を配置`}
          aria-pressed={positionPlacement ? isArmed(item.part) : undefined}
          title={positionPlacement
            ? `${item.label}を選び、キャンバスで連続配置`
            : `${item.label}を配置 · ドラッグして位置を指定`}
          draggable="true"
          ondragstart={(event) => drag(event, item.part)}
          ondragend={onenddrag}
          onclick={() => onplace(item.part)}
        >
          {#if item.part.type === "builtin"}<SymbolThumbnail
              {images}
              definition={builtinDefinition(item.part.template)}
            />
          {:else if item.definition}<SymbolThumbnail
              {images}
              definition={item.definition}
            />
          {:else}<svg
              aria-hidden="true"
              viewBox="0 0 40 32"
              fill="none"
              stroke="currentColor"
              stroke-width="1.5"
            >
              {#if item.part.type === "basic" && item.part.kind === "rectangle"}<rect
                  x="6"
                  y="6"
                  width="28"
                  height="20"
                  rx="1"
                />
              {:else if item.part.type === "basic" && item.part.kind === "terminal"}<rect
                  x="5"
                  y="9"
                  width="30"
                  height="14"
                  rx="7"
                />
              {:else if item.part.type === "basic" && item.part.kind === "processBox"}<path
                  d="M6 8H34V24H6ZM11 8V24M29 8V24"
                />
              {:else if item.part.type === "basic" && item.part.kind === "ellipse"}<ellipse
                  cx="20"
                  cy="16"
                  rx="14"
                  ry="10"
                />
              {:else if item.part.type === "basic" && (item.part.kind === "logicSetReset" || item.part.kind === "logicTimer")}<rect
                  x="9"
                  y="4"
                  width="22"
                  height="24"
                /><text
                  x="20"
                  y="22"
                  text-anchor="middle"
                  stroke="none"
                  fill="currentColor"
                  font-size="13"
                  >{item.part.kind === "logicTimer" ? "T" : "SR"}</text
                >
              {:else if item.part.type === "basic" && isPolygonPreset(item.part.kind)}<polygon
                  points={polygonPresetIcon(item.part.kind, {
                    x: 6,
                    y: 6,
                    width: 28,
                    height: 20,
                  })}
                />
              {:else if item.part.type === "basic" && item.part.kind === "text"}<path
                  d="M10 6h20M20 6v20M15 26h10"
                />
              {:else if item.part.type === "basic" && item.part.kind === "line"}<path
                  d="M6 26L34 6"
                />
              {:else if item.part.type === "basic" && item.part.kind === "level"}<rect
                  x="14"
                  y="4"
                  width="12"
                  height="24"
                /><rect
                  x="14"
                  y="16"
                  width="12"
                  height="12"
                  fill="currentColor"
                />
              {:else if item.part.type === "basic" && item.part.kind === "navButton"}<rect
                  x="4"
                  y="9"
                  width="32"
                  height="14"
                  rx="4"
                /><path d="M15 16h10M21 12l4 4-4 4" />
              {:else if item.part.type === "basic" && item.part.kind === "pageList"}<path
                  d="M4 6h14v8H4zM22 6h14v8H22zM4 18h14v8H4zM22 18h14v8H22z"
                />
              {:else if item.part.type === "basic" && item.part.kind === "alarmBadge"}<rect
                  x="8"
                  y="9"
                  width="24"
                  height="14"
                  rx="2"
                /><rect x="11" y="12" width="18" height="8" rx="1" />
              {:else if item.part.type === "basic" && item.part.kind === "alarmBanner"}<rect
                  x="5"
                  y="11"
                  width="30"
                  height="10"
                  rx="2"
                /><path d="M8 16h13M25 16h7" />
              {:else if item.part.type === "basic" && item.part.kind === "eventList"}<rect
                  x="5"
                  y="5"
                  width="30"
                  height="22"
                  rx="2"
                /><path d="M5 11h30M9 16h22M9 22h22" />
              {:else if item.part.type === "basic" && item.part.kind === "trend"}<path
                  d="M6 5v22h30M10 21l7-7 6 5 6-10 6 5"
                />
              {:else if item.part.type === "basic" && item.part.kind === "clock"}<circle
                  cx="20"
                  cy="16"
                  r="10"
                /><path d="M20 10v6l4 3" />
              {:else if item.part.type === "basic" && item.part.kind === "switch"}<rect
                  x="5"
                  y="10"
                  width="30"
                  height="12"
                  rx="2"
                /><rect
                  x="7"
                  y="12"
                  width="13"
                  height="8"
                  fill="currentColor"
                />
              {:else if item.part.type === "basic" && item.part.kind === "table"}<path
                  d="M6 6h28v20H6zM6 13h28M6 20h28M15 6v20M25 6v20"
                />
              {:else}<path d="M6 6h14v20h14" stroke-width="3" />{/if}
            </svg>{/if}
        </button>
      </ContextActions>
    {/each}
  </div>
  {#if !items.length}<span class="empty">部品の☆から登録</span>{/if}
  <button
    class="browse"
    aria-label="部品パネルを開く"
    title="部品パネルを開く"
    onclick={onbrowse}>＋</button
  >
</section>

<style>
  .favorites-dock {
    display: flex;
    align-items: center;
    align-self: center;
    flex-shrink: 0;
    gap: 4px;
    max-width: calc(100% - 24px);
    margin: 6px 12px;
    padding: 4px 8px;
    border: 1px solid var(--banto-border);
    border-radius: 12px;
    background: var(--studio-panel, var(--banto-surface));
    box-shadow: 0 3px 12px #316e8414;
  }
  .dock-items {
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    min-width: 0;
    scrollbar-width: thin;
  }
  .dock-items > :global(*) {
    flex-shrink: 0;
  }
  button {
    display: grid;
    place-items: center;
    height: 40px;
    width: 46px;
    background: transparent;
    border: 0;
    border-radius: 5px;
    color: var(--banto-text);
    cursor: pointer;
  }
  .dock-part[aria-pressed="true"] {
    background: var(--studio-selection, var(--banto-surface-hover));
    box-shadow: inset 0 0 0 1px var(--banto-primary);
  }
  button:hover {
    background: var(--studio-selection, var(--banto-surface-hover));
  }
  button:focus-visible {
    outline: none;
    box-shadow: inset var(--banto-focus-ring);
  }
  .dock-part {
    padding: 4px;
    cursor: grab;
  }
  .dock-part :global(svg) {
    width: 34px;
    height: 30px;
  }
  .browse {
    width: 34px;
    flex-shrink: 0;
    border-left: 1px solid var(--banto-border);
    border-radius: 0;
    font-size: 28px;
    font-weight: 300;
  }
  .empty {
    font-size: 11px;
    color: var(--banto-text-muted);
    white-space: nowrap;
  }
</style>
