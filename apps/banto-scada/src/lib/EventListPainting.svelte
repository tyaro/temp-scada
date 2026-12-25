<script lang="ts">
  // 画面に置く警報・履歴の一覧。仕様: docs/design/graphics/event-list-part.md
  import AlarmCurrentList from "./alarm-list/AlarmCurrentList.svelte";
  import AlarmHistoryList from "./alarm-list/AlarmHistoryList.svelte";
  import OperationHistoryList from "./alarm-list/OperationHistoryList.svelte";
  import type { EventListShape, NavTarget } from "./project";
  let {
    shape,
    width,
    height,
    sample = false,
    onnavigate,
  }: {
    shape: EventListShape;
    width: number;
    height: number;
    /** 編集画面。実際の警報を読まず、見本の行を出す。 */
    sample?: boolean;
    /** 「一覧を開く」を押したとき。無いときはボタンを出さない（編集中・埋め込みなど）。 */
    onnavigate?: (target: NavTarget) => void;
  } = $props();
</script>

{#if shape.source === "alarmHistory"}
  <AlarmHistoryList {shape} {width} {height} {sample} {onnavigate} />
{:else if shape.source === "operationHistory"}
  <OperationHistoryList {shape} {width} {height} {sample} {onnavigate} />
{:else}
  <AlarmCurrentList {shape} {width} {height} {sample} {onnavigate} />
{/if}
