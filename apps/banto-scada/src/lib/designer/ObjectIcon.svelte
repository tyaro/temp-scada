<script lang="ts">
  import SymbolThumbnailReference from "./SymbolThumbnailReference.svelte";
  import type { ScreenObject, SymbolDefinition } from "../project";
  import { polygonLocalPoints, polygonPointsAttribute } from "../polygon";
  let {
    object,
    definition,
    thumbnailId,
  }: {
    object: ScreenObject;
    definition?: SymbolDefinition;
    /** 定義の縮小図の元（`SymbolThumbnailSources`）の id。定義と組で渡す。 */
    thumbnailId?: string;
  } = $props();
</script>

{#if definition && thumbnailId}<SymbolThumbnailReference
    {definition}
    sourceId={thumbnailId}
  />{:else}
  <svg
    aria-hidden="true"
    width="22"
    height="22"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.5"
  >
    {#if object.shape.type === "rectangle"}<rect
        x="3"
        y="5"
        width="18"
        height="14"
        rx={object.shape.form?.type === "rounded" ? 6 : 1}
      />{#if object.shape.form?.type === "sideLines"}<path
          d="M7 5V19M17 5V19"
        />{/if}
    {:else if object.shape.type === "ellipse"}<ellipse
        cx="12"
        cy="12"
        rx="9"
        ry="7"
      />
    {:else if object.shape.type === "polygon"}<polygon
        points={polygonPointsAttribute(
          polygonLocalPoints({
            width: 18,
            height: 14,
            shape: object.shape,
          }).map((p) => ({ x: p.x + 3, y: p.y + 5 })),
        )}
      />
    {:else if object.shape.type === "screenView"}<rect
        x="2"
        y="3"
        width="20"
        height="15"
        rx="1"
      /><path d="M8 22h8M12 18v4M5 7h8v7H5zM16 7h3M16 11h3" />
    {:else if object.shape.type === "navButton"}<rect
        x="2"
        y="6"
        width="20"
        height="12"
        rx="3"
      /><path d="M9 12h6M13 9l3 3-3 3" />
    {:else if object.shape.type === "pageList"}<path
        d="M3 4h8v6H3zM13 4h8v6h-8zM3 14h8v6H3zM13 14h8v6h-8z"
      />
    {:else if object.shape.type === "image"}<rect
        x="3"
        y="4"
        width="18"
        height="16"
        rx="1"
      /><circle cx="8" cy="9" r="2" /><path d="M3 18l6-6 4 4 3-5 5 7" />
    {:else if object.shape.type === "text"}<path
        d="M4 5h16M12 5v15M8 20h8M4 5v3M20 5v3"
      />
    {:else if object.shape.type === "alarmBadge"}<rect
        x="3"
        y="7"
        width="18"
        height="10"
        rx="2"
      /><rect x="6" y="9.5" width="12" height="5" rx="1" />
    {:else if object.shape.type === "alarmBanner"}<rect
        x="2"
        y="8"
        width="20"
        height="8"
        rx="1.5"
      /><path d="M4.5 12h9M16 12h3.5" />
    {:else if object.shape.type === "eventList"}<rect
        x="2"
        y="4"
        width="20"
        height="16"
        rx="1.5"
      /><path d="M2 8.5h20M5 12.5h14M5 16.5h14" />
    {:else if object.shape.type === "trend"}<path
        d="M3 4v16h18M6 16l4-5 4 3 6-8"
      />
    {:else if object.shape.type === "clock"}<circle
        cx="12"
        cy="12"
        r="8"
      /><path d="M12 7v5l3 2" />
    {:else if object.shape.type === "switch"}<rect
        x="2"
        y="7"
        width="20"
        height="10"
        rx="1.5"
      /><rect x="3.5" y="8.5" width="8.5" height="7" fill="currentColor" />
    {:else if object.shape.type === "table"}<path
        d="M3 5h18v14H3zM3 10h18M3 15h18M9 5v14M15 5v14"
      />
    {:else if object.shape.type === "level"}<rect
        x="8"
        y="3"
        width="8"
        height="18"
      /><path d="M8 13h8v8H8z" fill="currentColor" />
    {:else if object.shape.type === "polyline"}<path
        d="M3 19h7V6h11M17 2l4 4-4 4"
      />
    {:else}<rect x="3" y="3" width="7" height="7" rx="1" /><rect
        x="14"
        y="3"
        width="7"
        height="7"
        rx="1"
      /><rect x="3" y="14" width="7" height="7" rx="1" /><rect
        x="14"
        y="14"
        width="7"
        height="7"
        rx="1"
      />{/if}
  </svg>
{/if}

<style>
  svg {
    flex-shrink: 0;
    color: var(--banto-text-muted);
  }
</style>
