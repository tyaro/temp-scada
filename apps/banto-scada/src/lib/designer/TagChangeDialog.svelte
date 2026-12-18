<script lang="ts" module>
  import { createLostTagChanges, type EquipmentTag } from "../tagout";

  /**
   * 応答を失った掛け外しの控え（#492 オーナー、#315 T2b）。窓の中のすべての
   * 小窓で共有し、閉じて開き直しても送り直させない。
   */
  const lostChanges = createLostTagChanges();

  /** 小窓に出す機器。外すときの機器番号は札が持つ（掛けたときのもの）。 */
  export interface TagDialogEquipment {
    code: string;
    name: string;
  }
  export type TagDialogRequest =
    | { kind: "place"; equipmentId: string; equipment: TagDialogEquipment }
    | { kind: "remove"; tag: EquipmentTag; equipment: TagDialogEquipment };
</script>

<script lang="ts">
  import { Modal } from "@banto/ui";
  import {
    formatTagTime,
    LOST_TAG_CHANGE_REOPEN_TEXT,
    LOST_TAG_CHANGE_SETTLED_TEXT,
    LOST_TAG_CHANGE_UNSETTLED_TEXT,
    normalizeTagReason,
    recheckTagChange,
    requestTagChange,
    tagChangeKey,
    tagChangePendingText,
    lostTagChangeSettled,
    MAX_TAG_REASON_CHARS,
    tagOperatorChanged,
    tagPlacedByText,
    type Reread,
    type TagChangeOutcome,
    type TagChangeTarget,
    type TagoutHost,
  } from "../tagout";

  /**
   * 札を掛ける・外す小窓（equipment-tagout §7・§8、#315 T3b）。機器の小窓の
   * 札の欄（T3b）と Runtime の札の一覧の窓（T4a）が使う。札は server（Editor
   * は模擬）が持ち、ここは掛け外しを頼むだけ。書込みを止める判定は host が
   * 行う（§5）。応答を失った掛け外しはこの小窓から送り直さない（#492）。
   */
  let {
    host,
    projectId,
    projectDigest,
    locked,
    refresh,
    currentTags,
  }: {
    host: TagoutHost;
    projectId: string;
    projectDigest: string;
    /**
     * 掛け外しを送れない理由（実 Hub の購読中の模擬）。小窓は開き、理由を
     * 出して送信だけを止める。
     */
    locked: string | null;
    /** 一覧を読み直す。知らせを受けられる一覧を読めたら `true`。 */
    refresh: Reread;
    /**
     * 読み直した後の札（信じられる一覧が無ければ `null`）。応答を失った
     * 要求の控えは、これで前の要求がもう効き得ないと分かるときだけ消す（#506 オーナー）。
     */
    currentTags: () => readonly EquipmentTag[] | null;
  } = $props();

  /** §7 の注記。掛ける・外す小窓の両方に出す。 */
  const SCOPE_NOTE =
    "この札は、すべての端末の SCADA からの操作を止めます。現場の盤からの操作は止まりません。現場の安全隔離・非常停止の代わりではなく、機器が止まっていることも示しません。";
  /** 模擬の札の注記。止めるのはこの画面の模擬の書込みだけ（#492 オーナー）。 */
  const SIMULATED_SCOPE_NOTE =
    "この模擬の札は、この画面の模擬の書込みだけを止めます。ほかの端末・実際の機器には効きません。実際の札も現場の盤からの操作は止めず、現場の安全隔離・非常停止の代わりではありません。";

  let dialog = $state.raw<TagDialogRequest | null>(null);
  let reason = $state("");
  let problem = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  /** 送った掛け外しの答えを待っている（成立と見せない。S9b-5c）。 */
  let waiting = $state(false);
  /** 応答を失った掛け外し。送信のボタンを出さず「状態を再確認」だけにする。 */
  let unknown = $state<Extract<TagChangeOutcome, { kind: "unknown" }> | null>(
    null,
  );
  let opener: HTMLElement | null = null;

  /**
   * 操作する利用者（tagout-operator-identity §7）。Editor の模擬の札は確かめない。
   * 運用でログイン・権限が無ければ、小窓は開くが送らせない（`locked` の欄に出す）。
   */
  const operator = $derived(
    host.simulated ? null : (host.operator?.() ?? null),
  );
  /** 送れない理由。呼び出し元の理由（模擬）を先に出す。 */
  const blocked = $derived(locked ?? operator?.blocked ?? null);
  /** 開いたときの利用者（区分と ID）。確かめられなければ、最初に分かった人。 */
  let openedBy: string | null = null;
  $effect(() => {
    const now = operator?.key ?? null;
    if (!dialog || busy) return;
    if (openedBy === null) openedBy = now;
    // 替わったら送らずに閉じる。前の人の操作を次の人の名前で送らない。
    else if (tagOperatorChanged(openedBy, now)) dialog = null;
  });

  const targetOf = (request: TagDialogRequest): TagChangeTarget =>
    request.kind === "place"
      ? { kind: "place", projectId, equipmentId: request.equipmentId }
      : { kind: "remove", tagId: request.tag.id };
  const keyOf = (request: TagDialogRequest) => tagChangeKey(targetOf(request));

  /** 小窓を開く。閉じたらフォーカスを `from` へ戻す。 */
  export function open(next: TagDialogRequest, from: HTMLElement | null) {
    opener = from;
    reason = "";
    problem = null;
    error = null;
    openedBy = operator?.key ?? null;
    // 前に応答を失った同じ掛け外しは、開き直しても送らせない（#492）。
    unknown = lostChanges.lost(keyOf(next))
      ? { kind: "unknown", confirmed: false, text: LOST_TAG_CHANGE_REOPEN_TEXT }
      : null;
    dialog = next;
  }
  function close() {
    if (busy) return;
    dialog = null;
  }

  async function submit() {
    if (!dialog || busy || unknown || blocked !== null) return;
    if (tagOperatorChanged(openedBy, operator?.key ?? null)) {
      dialog = null;
      return;
    }
    // host が受付時の利用者と照らす鍵。画面の反映が遅れていても、開いたとき
    // の人と違えば host が断る（#594 オーナー）。模擬の札は確かめない。
    const expected = openedBy ?? operator?.key ?? null;
    if (!host.simulated && expected === null) return;
    const normalized = normalizeTagReason(reason);
    if (!normalized.ok) {
      problem = normalized.problem;
      return;
    }
    if (dialog.kind === "place" && normalized.value === null) {
      problem = "理由を入れてください";
      return;
    }
    problem = null;
    error = null;
    busy = true;
    waiting = true;
    const current = dialog;
    const outcome = await requestTagChange(
      // 答え（成立・拒否・応答なし）を受けたら待ちの文を消す。読み直しの間は出さない。
      () =>
        (current.kind === "place"
          ? host.place(
              {
                projectId,
                projectDigest,
                equipmentId: current.equipmentId,
                reason: normalized.value ?? "",
              },
              expected ?? "",
            )
          : host.remove(
              {
                projectId: current.tag.projectId,
                equipmentId: current.tag.equipmentId,
                tagId: current.tag.id,
                ...(normalized.value === null
                  ? {}
                  : { reason: normalized.value }),
              },
              expected ?? "",
            )
        ).finally(() => (waiting = false)),
      refresh,
    );
    busy = false;
    waiting = false;
    if (outcome.kind === "done") dialog = null;
    else if (outcome.kind === "refused") error = outcome.text;
    else {
      lostChanges.mark(keyOf(current));
      unknown = outcome;
    }
  }

  /** 応答を失った後は、送り直さずに読み直しだけを許す（#492 オーナー）。 */
  async function recheck() {
    if (busy || !dialog) return;
    busy = true;
    const target = targetOf(dialog);
    const result = await recheckTagChange(refresh);
    // 読めただけでは消さない。前の要求がもう効き得ないときだけ（#506 オーナー）。
    const settled =
      result.confirmed && lostTagChangeSettled(target, currentTags());
    unknown = lostChanges.settle(tagChangeKey(target), settled)
      ? { ...result, text: LOST_TAG_CHANGE_SETTLED_TEXT }
      : result.confirmed
        ? { ...result, text: LOST_TAG_CHANGE_UNSETTLED_TEXT }
        : result;
    busy = false;
  }
</script>

<Modal
  open={!!dialog}
  title={dialog?.kind === "remove" ? "札を外す" : "札を掛ける"}
  onclose={close}
  focusFallback={() => opener}
>
  {#if dialog}
    <form
      class="tag-dialog"
      data-tagout-dialog={dialog.kind}
      onsubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      {#if host.simulated}<p class="simulated" data-tagout-simulated>
          模擬: scada-server へは送らず、この画面の中だけで札を掛け外しします
        </p>{/if}
      <dl>
        {#if operator}<dt>操作する人</dt>
          <dd data-tagout-operator>{operator.name}</dd>{/if}
        <dt>機器</dt>
        <dd>
          {dialog.equipment.code}{dialog.equipment.name
            ? ` · ${dialog.equipment.name}`
            : ""}
        </dd>
        {#if dialog.kind === "remove"}
          <dt>掛けた人</dt>
          <dd>{tagPlacedByText(dialog.tag)}</dd>
          <dt>掛けた端末</dt>
          <dd>{dialog.tag.placedFrom.name}</dd>
          <dt>時刻</dt>
          <dd>{formatTagTime(dialog.tag.placedAtMs)}</dd>
          <dt>理由</dt>
          <dd class="reason">{dialog.tag.reason}</dd>
        {/if}
      </dl>
      <label>
        {dialog.kind === "place"
          ? "理由（必須）"
          : "外す理由（掛けた本人でなければ必須）"}
        <input
          type="text"
          bind:value={reason}
          maxlength={MAX_TAG_REASON_CHARS * 2}
          aria-invalid={problem ? "true" : undefined}
          data-tagout-reason
        />
      </label>
      {#if problem}<p class="problem" role="alert" data-tagout-problem>
          {problem}
        </p>{/if}
      <!-- 送れないときは注記を出さず理由だけを出す。 -->
      {#if !blocked}<p class="note" data-tagout-note>
          {host.simulated ? SIMULATED_SCOPE_NOTE : SCOPE_NOTE}
        </p>{/if}
      {#if blocked}<p class="locked" role="status" data-tagout-locked>
          {blocked}
        </p>{/if}
      {#if waiting && !host.simulated}<p
          class="pending"
          role="status"
          data-tagout-pending
        >
          {tagChangePendingText(dialog.kind)}
        </p>{/if}
      {#if error}<p class="error" role="alert" data-tagout-error>
          {error}
        </p>{/if}
      {#if unknown}<p
          class="error"
          role="alert"
          data-tagout-unknown-outcome
          data-tagout-confirmed={unknown.confirmed ? "true" : "false"}
        >
          {unknown.text}
        </p>{/if}
      <div class="actions">
        <button type="button" onclick={close} disabled={busy}
          >{unknown || waiting ? "閉じる" : "取消"}</button
        >{#if unknown}<button
            type="button"
            class="execute"
            data-tagout-recheck
            disabled={busy}
            onclick={recheck}>状態を再確認</button
          >{:else}<button
            type="submit"
            class="execute"
            disabled={busy || blocked !== null}
            >{dialog.kind === "place" ? "掛ける" : "外す"}</button
          >{/if}
      </div>
    </form>
  {/if}
</Modal>

<style>
  .tag-dialog {
    display: grid;
    gap: 8px;
    min-width: min(420px, 80vw);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 2px 12px;
    margin: 0;
  }
  dt {
    color: var(--banto-text-muted, var(--banto-text));
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .reason {
    white-space: pre-wrap;
  }
  label {
    display: grid;
    gap: 2px;
  }
  p {
    margin: 0;
  }
  .note {
    font-size: 12px;
    color: var(--banto-text-muted, var(--banto-text));
  }
  .problem,
  .error {
    color: var(--banto-danger);
  }
  .pending {
    font-size: 12px;
    font-weight: 600;
  }
  .locked {
    font-size: 12px;
    font-weight: 600;
  }
  .simulated {
    font-size: 12px;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
