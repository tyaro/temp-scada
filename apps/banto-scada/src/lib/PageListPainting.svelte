<script lang="ts">
  // 画面の一覧の描画。仕様: docs/design/graphics/page-list.md
  import NavButtonPainting from "./NavButtonPainting.svelte";
  import { navButtonIsCurrent } from "./nav-button";
  import { pageListCells } from "./page-list";
  import type { NavTarget, PageListShape } from "./project";
  import { TEXT_FONT } from "./text-layout";
  let {
    shape,
    width,
    height,
    screens,
    currentScreenId,
    editing = false,
    onnavigate,
  }: {
    shape: PageListShape;
    width: number;
    height: number;
    screens: readonly { id: string; name: string }[];
    currentScreenId?: string;
    /** 編集中。ボタンの間も選択でき、画面が無いときは枠を示す。 */
    editing?: boolean;
    /** 表示確認・運転表示で押したとき。無いときは押せない（編集中・埋め込み）。 */
    onnavigate?: (target: NavTarget) => void;
  } = $props();
  const cells = $derived(pageListCells(shape, width, height, screens));
</script>

<g data-page-list>
  {#if editing}<rect
      {width}
      {height}
      fill="transparent"
      stroke={cells.length ? "none" : shape.fill}
      stroke-dasharray="6 4"
    />{#if !cells.length}<text
        data-page-list-empty
        x={width / 2}
        y={height / 2}
        dominant-baseline="central"
        text-anchor="middle"
        pointer-events="none"
        font-family={TEXT_FONT}
        font-size={shape.fontSize}
        fill={shape.textColor}>画面の一覧（画面なし）</text
      >{/if}{/if}
  {#each cells as cell (cell.screenId)}
    {@const target = { kind: "screen", screenId: cell.screenId } as const}
    {@const press = (event: Event) => {
      event.stopPropagation();
      onnavigate?.(target);
    }}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (tabindex は button role と同時にだけ付く) -->
    <g
      transform={`translate(${cell.x} ${cell.y})`}
      data-page-link={cell.screenId}
      class:page-link={!!onnavigate}
      role={onnavigate ? "button" : undefined}
      tabindex={onnavigate ? 0 : undefined}
      aria-label={onnavigate ? `${cell.button.label}へ移る` : undefined}
      onclick={onnavigate ? press : undefined}
      onkeydown={onnavigate
        ? (event) => {
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            press(event);
          }
        : undefined}
    >
      <NavButtonPainting
        shape={cell.button}
        width={cell.width}
        height={cell.height}
        current={navButtonIsCurrent(cell.button, currentScreenId)}
      />
    </g>
  {/each}
</g>

<style>
  .page-link {
    cursor: pointer;
  }
</style>
