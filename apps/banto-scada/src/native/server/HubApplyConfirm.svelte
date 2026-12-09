<script lang="ts">
  import { ConfirmDialog } from "@banto/ui";
  import { hubApplyConfirmText } from "./hub-apply";
  import type { HubApplyState } from "./hub-apply.svelte";

  // 取消が既定のフォーカス（ConfirmDialog は確定の釦に置かない）。
  let { apply }: { apply: HubApplyState } = $props();
</script>

<ConfirmDialog
  open={apply.confirming && !!apply.pinned}
  title="Hub を運用に適用"
  message={apply.pinned ? hubApplyConfirmText(apply.pinned) : ""}
  confirmLabel="運用に適用"
  cancelLabel="取消"
  onconfirm={() => void apply.confirm()}
  oncancel={() => apply.cancel()}
/>
