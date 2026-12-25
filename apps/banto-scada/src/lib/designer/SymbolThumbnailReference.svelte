<script lang="ts">
  import type { SymbolDefinition } from "../project";
  /** `SymbolThumbnailSources` が描いた縮小図を、測り直さずに同じ大きさで写す。 */
  let {
    definition,
    sourceId,
  }: { definition: SymbolDefinition; sourceId: string } = $props();
</script>

<svg
  aria-hidden="true"
  data-symbol-thumbnail={definition.id}
  viewBox={`0 0 ${definition.width} ${definition.height}`}
  preserveAspectRatio="xMidYMid meet"
>
  <use href={`#${sourceId}`} />
</svg>

<style>
  svg {
    width: 22px;
    height: 22px;
    flex-shrink: 0;
    display: block;
    pointer-events: none;
  }
</style>
