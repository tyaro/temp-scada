<script lang="ts">
  import SymbolThumbnail from "./SymbolThumbnail.svelte";
  import type { SymbolDefinition } from "../project";
  /**
   * 一覧の行が参照する縮小図の元を、定義ごとに 1 つだけ描く。文字の収まりは書込みと計測を
   * 交互に行い、そのたびに画面全体のレイアウトが走るので、行ごとに描くと配置の数だけ固まる。
   * 計測は大きさに依存するので、行と同じ 22px で描く。display: none では計測できない。
   */
  let {
    definitions,
    images,
    sourceId,
  }: {
    definitions: readonly SymbolDefinition[];
    images?: ReadonlyMap<
      string,
      { url: string; width: number; height: number }
    >;
    sourceId: (definitionId: string) => string;
  } = $props();
</script>

<div aria-hidden="true" data-symbol-thumbnail-sources>
  {#each definitions as definition (definition.id)}
    <div>
      <SymbolThumbnail
        {images}
        {definition}
        compact
        sourceId={sourceId(definition.id)}
      />
    </div>
  {/each}
</div>

<style>
  /*
   * 画面の外へ出して隠す。visibility: hidden は <pattern> の中身へ継がれ、参照した側の
   * 模様まで消える。
   */
  [data-symbol-thumbnail-sources] {
    position: absolute;
    left: -10000px;
    width: 22px;
    height: 22px;
    overflow: hidden;
    pointer-events: none;
  }
  div > div {
    position: absolute;
    top: 0;
    left: 0;
  }
</style>
