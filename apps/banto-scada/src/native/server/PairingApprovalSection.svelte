<script lang="ts">
  import { tick, untrack } from "svelte";
  import { Button, Modal } from "@banto/ui";
  import {
    canApprove,
    canRefuse,
    NAME_REGISTERED_TEXT,
    PAIRING_QUESTION,
    pairingErrorText,
    pairingNumberShown,
    pairingStateText,
    secondsLeftAt,
    secondsLeftText,
    shownPairings,
    type ShownPairing,
  } from "./pairing-approval";
  import type { ServerHost, ServerSettingsHost } from "./server-status";

  /**
   * server の状態の窓の「承認待ち」（段階 3 A3、設計 §5.3・§5.4.7）。明かしの済んだ
   * 申し込みを出し、Editor では 1 件を開いた承認の小窓で、運用者が番号を見比べてから
   * 承認・拒否する。小窓の既定のフォーカスは拒否（番号を見ずに Enter で承認させない）。
   *
   * 承認・拒否は小窓を開いたときの申し込みの `pairingId` を渡す。一覧が読み直されて
   * その申し込みが消えたら（時間切れ・端末の中止・申し込み直し）、小窓は承認できない
   * 状態に替わる。別の申し込みに付け替えない。
   */
  let {
    open,
    host,
    settings,
    allowed,
    changes,
  }: {
    open: boolean;
    host: ServerHost;
    /** Editor だけが渡す（承認・拒否）。 */
    settings?: ServerSettingsHost;
    /** 承認してよい人か。拒否は誰でもできる（何も許さない操作）。 */
    allowed: boolean;
    /** host の変化の知らせの回数。変わると一覧を読み直す。 */
    changes: number;
  } = $props();

  let pairings = $state.raw<ShownPairing[] | null>(null);
  let listIssue = $state<string | null>(null);
  let generation = 0;
  /** 残りの秒を数える画面の時計。 */
  let now = $state(Date.now());

  /** 小窓で開いた申し込みの id。一覧から消えても id は替えない。 */
  let selectedId = $state<string | null>(null);
  /** 小窓を開いたときの申し込み（一覧から消えた後も番号と名前を出す）。 */
  let selectedLast = $state.raw<ShownPairing | null>(null);
  let deciding = $state(false);
  let decideIssue = $state<string | null>(null);
  let dialog = $state<HTMLElement>();

  const selected = $derived(
    selectedId === null
      ? null
      : (pairings?.find((p) => p.pairingId === selectedId) ?? null),
  );
  /** 開いた申し込みが一覧から消えた（時間切れ・中止・差し替え・拒否）。 */
  const selectedGone = $derived(selectedId !== null && selected === null);
  const selectedLeft = $derived(selected ? secondsLeftAt(selected, now) : 0);
  const shown = $derived(selected ?? selectedLast);
  const shownNumber = $derived(shown ? pairingNumberShown(shown) : null);
  /** 時間切れ（数えた残りが 0、または 0 に達して一覧から消えた）。 */
  const expired = $derived(
    shown !== null &&
      (selected
        ? selectedLeft <= 0
        : selectedLast !== null && secondsLeftAt(selectedLast, now) <= 0),
  );

  $effect(() => {
    void changes;
    if (!open) {
      generation += 1;
      return;
    }
    untrack(() => void load());
  });

  $effect(() => {
    if (!open) {
      untrack(() => {
        selectedId = null;
        selectedLast = null;
        decideIssue = null;
      });
      return;
    }
    // 残りの秒を 1 秒ごとに数え直す（一覧の読み直しは server の知らせで）。
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    // 小窓を開いた申し込みの最後の形を覚える（消えた後も番号を出すため）。
    if (selected) untrack(() => (selectedLast = selected));
  });

  async function load() {
    const mine = ++generation;
    try {
      const list = await host.pairings();
      if (mine !== generation) return;
      now = Date.now();
      pairings = shownPairings(list, now);
      listIssue = null;
    } catch (error) {
      if (mine !== generation) return;
      listIssue = pairingErrorText("list", error);
    }
  }

  async function openDialog(p: ShownPairing) {
    selectedId = p.pairingId;
    selectedLast = p;
    decideIssue = null;
    // Modal は開いたとき × にフォーカスを置く。その後で拒否へ移す（§5.4.7）。
    await tick();
    setTimeout(() => {
      dialog
        ?.closest('[role="dialog"]')
        ?.querySelector<HTMLElement>("[data-pairing-refuse]")
        ?.focus();
    });
  }

  function closeDialog() {
    if (deciding) return;
    selectedId = null;
    selectedLast = null;
    decideIssue = null;
  }

  async function decide(approve: boolean) {
    const id = selectedId;
    if (!settings || id === null || deciding) return;
    deciding = true;
    decideIssue = null;
    try {
      if (approve) await settings.approvePairing(id);
      else await settings.refusePairing(id);
      deciding = false;
      closeDialog();
    } catch (error) {
      decideIssue = pairingErrorText(approve ? "approve" : "refuse", error);
    } finally {
      deciding = false;
      void load();
    }
  }
</script>

<section class="part" data-server-pairings>
  <h3>承認待ち</h3>
  <p class="detail">
    番号を見比べる登録の申し込みです。端末の画面の番号と同じときだけ承認してください。{#if !settings}承認・拒否は
      Editor で行います。{/if}
  </p>
  {#if listIssue}<p class="notice" role="alert">{listIssue}</p>{/if}
  {#if pairings === null}
    {#if !listIssue}<p role="status">読んでいます…</p>{/if}
  {:else if pairings.length === 0}
    <p class="detail" data-server-pairings-empty>承認待ちはありません。</p>
  {:else}
    <table>
      <thead>
        <tr>
          <th scope="col">端末の名前</th>
          <th scope="col">接続元</th>
          <th scope="col">残り</th>
          <th scope="col">状態</th>
          {#if settings}<th scope="col"
              ><span class="visually-hidden">操作</span></th
            >{/if}
        </tr>
      </thead>
      <tbody>
        {#each pairings as p (p.pairingId)}
          {@const left = secondsLeftAt(p, now)}
          <tr data-server-pairing={p.pairingId} data-state={p.state}>
            <td>
              <span data-pairing-name>{p.terminalName}</span>
              {#if p.nameRegistered}<span
                  class="detail warn"
                  data-pairing-name-registered>{NAME_REGISTERED_TEXT}</span
                >{/if}
            </td>
            <td class="id" data-pairing-peer>{p.peer}</td>
            <td data-pairing-left>{secondsLeftText(left)}</td>
            <td data-pairing-state>{pairingStateText(p)}</td>
            {#if settings}
              <td>
                <button
                  type="button"
                  onclick={() => void openDialog(p)}
                  data-pairing-open>確かめる</button
                >
              </td>
            {/if}
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

{#if settings}
  <Modal
    open={open && selectedId !== null}
    title="登録の申し込みの承認"
    width="440px"
    onclose={closeDialog}
    onRequestClose={() => !deciding}
  >
    {#if shown}
      <div
        class="approval"
        bind:this={dialog}
        data-pairing-dialog
        data-expired={expired}
      >
        <dl>
          <dt>端末の名前</dt>
          <dd data-pairing-dialog-name>{shown.terminalName}</dd>
          <dt>接続元</dt>
          <dd class="id">{shown.peer}</dd>
        </dl>
        {#if shown.nameRegistered}<p class="notice">
            {NAME_REGISTERED_TEXT}
          </p>{/if}
        {#if shownNumber}
          <p class="number" data-pairing-dialog-number>{shownNumber}</p>
          <p class="question" data-pairing-question>{PAIRING_QUESTION}</p>
        {:else}
          <p class="notice" data-pairing-no-number>
            番号の準備中です（端末の確かめを待っています）。番号が出るまで承認できません。
          </p>
        {/if}
        {#if expired}
          <p class="notice" role="alert" data-pairing-expired>
            時間切れです。承認できません。端末で申し込み直すと新しい番号になります。
          </p>
        {:else if selectedGone}
          <p class="notice" role="alert" data-pairing-gone>
            この申し込みはもうありません（端末の中止・申し込み直し・拒否の後）。承認できません。
          </p>
        {:else if selected}
          <p class="detail" data-pairing-dialog-left>
            {secondsLeftText(selectedLeft)}・{pairingStateText(selected)}
          </p>
          {#if selected.state === "approved"}<p class="detail">
              承認済みです。端末で「一致」が押されると登録されます。
            </p>{/if}
        {/if}
        {#if !allowed}<p class="notice" role="status" data-pairing-admin>
            承認できるのは管理者だけです。拒否は、ログインしなくてもできます。
          </p>{/if}
        {#if decideIssue}<p class="notice" role="alert" data-pairing-issue>
            {decideIssue}
          </p>{/if}
        <div class="actions">
          <Button
            variant="secondary"
            disabled={deciding ||
              !selected ||
              !canRefuse(selected, selectedLeft)}
            onclick={() => void decide(false)}
            data-pairing-refuse>拒否</Button
          >
          <Button
            variant="primary"
            disabled={deciding ||
              !allowed ||
              !selected ||
              !canApprove(selected, selectedLeft)}
            onclick={() => void decide(true)}
            data-pairing-approve>承認</Button
          >
        </div>
      </div>
    {/if}
  </Modal>
{/if}

<style>
  .part {
    display: grid;
    gap: 0.5rem;
    padding-top: 0.75rem;
    border-top: 1px solid var(--banto-border);
  }
  .part h3 {
    margin: 0;
    font-size: 0.95rem;
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .detail {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .warn {
    display: block;
    color: var(--banto-warning, #d97706);
  }
  .id {
    font-family: var(--banto-font-mono, monospace);
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  th,
  td {
    padding: 0.3rem 0.4rem;
    border-bottom: 1px solid var(--banto-border);
    text-align: left;
    vertical-align: top;
  }
  th {
    color: var(--banto-text-muted);
    font-weight: normal;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
  .approval {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.3rem 0.75rem;
    margin: 0;
    font-size: 0.9rem;
  }
  dt {
    color: var(--banto-text-muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .number {
    margin: 0;
    text-align: center;
    font-family: var(--banto-font-mono, monospace);
    font-size: 2.6rem;
    font-weight: 600;
    letter-spacing: 0.12em;
  }
  .question {
    margin: 0;
    text-align: center;
    font-weight: 600;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.5rem;
  }
</style>
