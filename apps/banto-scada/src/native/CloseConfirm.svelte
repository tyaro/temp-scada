<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { Modal } from "@banto/ui";
  import { createCloseConfirmation, type CloseView } from "./close";

  /** Whether closing now would lose the Editor's changes. */
  let { unsaved }: { unsaved?: () => boolean } = $props();

  // The confirmation before the window closes (product-owner design §6.1).
  let view = $state<CloseView>();
  const confirmation = createCloseConfirmation(
    invoke,
    listen,
    (next) => (view = next),
    () => unsaved?.() ?? false,
  );
  onDestroy(() => confirmation.dispose());
</script>

<Modal
  open={view?.kind === "lan_serving"}
  title="他の端末へ server を提供中"
  width="460px"
  onclose={() => void confirmation.answer("cancel")}
>
  <div class="close-confirm">
    <p>
      この端末は他の端末へ server を提供中です。閉じると、他の端末はこの server
      につながらなくなります（札の一覧・掛け外しを含む）。
    </p>
    <p class="note">
      トレイに残すと、窓を隠して server
      を動かし続けます。トレイのアイコンから開くか終了できます。
    </p>
    <div class="actions">
      <button type="button" onclick={() => void confirmation.answer("tray")}
        >トレイに残す</button
      >
      <button
        type="button"
        class="danger"
        onclick={() => void confirmation.answer("exit")}>終了する</button
      >
      <button type="button" onclick={() => void confirmation.answer("cancel")}
        >やめる</button
      >
    </div>
  </div>
</Modal>

<Modal
  open={view?.kind === "unsaved"}
  title="未保存の変更"
  width="420px"
  onclose={() => void confirmation.answer("cancel")}
>
  <div class="close-confirm">
    <p>
      保存していない変更、または適用していない入力があります。このまま終了すると失われます。
    </p>
    <p class="note">残すには「やめる」を押し、Project を保存してください。</p>
    <div class="actions">
      <button
        type="button"
        class="danger"
        onclick={() => void confirmation.answer("discard")}
        >保存せずに終了</button
      >
      <button type="button" onclick={() => void confirmation.answer("cancel")}
        >やめる</button
      >
    </div>
  </div>
</Modal>

<Modal
  open={view?.kind === "candidate"}
  title="終了の確認"
  width="420px"
  onclose={() => void confirmation.answer("cancel")}
>
  <div class="close-confirm">
    <p>未完了の変更候補があります。破棄して終了しますか。</p>
    <p class="note">
      キャンセルすると終了しません。記録操作の画面で候補を適用するか破棄できます。
    </p>
    <div class="actions">
      <button
        type="button"
        class="danger"
        onclick={() => void confirmation.answer("discard")}>破棄して終了</button
      >
      <button type="button" onclick={() => void confirmation.answer("cancel")}
        >キャンセル</button
      >
    </div>
  </div>
</Modal>

<Modal
  open={view?.kind === "tray_failed"}
  title="トレイに移せませんでした"
  width="420px"
  onclose={() => confirmation.dismiss()}
>
  <div class="close-confirm">
    <p role="alert">{view?.kind === "tray_failed" ? view.message : ""}</p>
    <div class="actions">
      <button type="button" onclick={() => confirmation.dismiss()}>OK</button>
    </div>
  </div>
</Modal>

<Modal
  open={view?.kind === "waiting" || view?.kind === "discarding"}
  title="終了しています"
  width="420px"
  closeOnOverlayClick={false}
  onRequestClose={() => false}
>
  <p class="close-confirm" role="status">
    {view?.kind === "discarding"
      ? "変更候補を破棄して終了します。"
      : "記録の操作が終わるまで待って終了します。"}
  </p>
</Modal>

<style>
  .close-confirm {
    display: grid;
    gap: 10px;
    margin: 0;
    font-size: 13px;
  }
  p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .note {
    color: var(--banto-text-muted);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
  button {
    padding: 4px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  button.danger {
    border-color: var(--banto-danger, #b42318);
    color: var(--banto-danger, #b42318);
  }
</style>
