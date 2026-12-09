<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import FirewallPanel from "./FirewallPanel.svelte";
  import {
    candidateMarks,
    candidateTitle,
    discoveryStateText,
    DISCOVERY_POLL_MS,
    unsupportedText,
    type DiscoveryHost,
    type DiscoverySnapshot,
  } from "./discovery";
  import { settingErrorText, type ConnectionSetting } from "./server-status";
  import type { FirewallHost } from "./firewall";

  /**
   * 段階 2 D2（scada-server と端末のつなぎ方 §4.4）: 共有の端末の接続の設定で、LAN に
   * 見つけた server を候補に出す。この欄がある間（共有を選んで窓を開いている間）だけ
   * 探し、消えると止める。候補を選ぶと URL の欄だけを埋める（serviceId・指紋・登録の
   * 符号は埋めない。見つけた答えは信じない）。
   */
  let {
    host,
    firewall,
    saved,
    disabled,
    onchoose,
  }: {
    host: DiscoveryHost;
    /** 防火壁の許可（UDP 5353）の案内（段階 2 D3）。無ければ出さない。 */
    firewall?: FirewallHost;
    /** 保存済みの接続先（登録済みの印と URL の変化の知らせに使う）。 */
    saved: ConnectionSetting | undefined;
    disabled: boolean;
    onchoose: (url: string) => void;
  } = $props();

  let snapshot = $state.raw<DiscoverySnapshot | null>(null);
  let issue = $state<string | null>(null);
  let starting = $state(false);
  let timer: ReturnType<typeof setInterval> | undefined;
  let alive = true;
  /** 読みの世代。探し直すと進め、古い答えは採らない。 */
  let generation = 0;
  /** host が振った、今の探索の番号（開始の答えで分かる）。 */
  let session: number | null = null;

  const stateText = $derived(discoveryStateText(snapshot, issue));
  /** 探していて 0 件: 防火壁の案内へ誘う。 */
  const noneFound = $derived(
    !issue &&
      snapshot?.state === "browsing" &&
      snapshot.candidates.length === 0,
  );
  /** 防火壁の欄を開いているか（開いたときだけ読む）。 */
  let firewallOpen = $state(false);

  async function start() {
    const mine = ++generation;
    starting = true;
    issue = null;
    try {
      const first = await host.start();
      if (!alive) {
        // 開始の答えを待つ間に窓が閉じた: 答えの番号で止める。
        void host.stop(first.session).catch(() => {});
        return;
      }
      if (mine !== generation) return;
      session = first.session;
      snapshot = first;
    } catch (error) {
      if (!alive || mine !== generation) return;
      issue = settingErrorText(error);
    } finally {
      if (mine === generation) starting = false;
    }
  }

  async function poll() {
    if (starting || issue || session === null) return;
    const mine = generation;
    try {
      const next = await host.list(session);
      if (!alive || mine !== generation) return;
      snapshot = next;
    } catch (error) {
      if (!alive || mine !== generation) return;
      issue = settingErrorText(error);
    }
  }

  onMount(() => {
    void start();
    timer = setInterval(() => void poll(), DISCOVERY_POLL_MS);
  });

  onDestroy(() => {
    alive = false;
    if (timer !== undefined) clearInterval(timer);
    // 窓を閉じた・ローカルに戻した: 今の番号の探索を止める（失敗しても host が自分で止まる）。
    // 開始の答えがまだなら、答えが来たとき（start の中）にその番号で止める。
    if (session !== null) void host.stop(session).catch(() => {});
  });
</script>

<section class="discovery" data-server-discovery>
  <div class="head">
    <h4>LAN に見つかった server</h4>
    <button
      type="button"
      disabled={starting}
      onclick={() => void start()}
      data-server-discovery-restart
      >{starting ? "探しています…" : "探し直す"}</button
    >
  </div>
  <p class="detail">
    候補を選ぶと URL の欄だけを埋めます。serviceId と証明書の指紋は server
    の端末の「server
    の状態」の窓で確かめて入れてください（見つけた答えは信じません）。
  </p>
  {#if stateText}
    <p
      class="detail"
      role="status"
      data-server-discovery-state={snapshot?.state ??
        (issue ? "failed" : "starting")}
    >
      {stateText}
    </p>
  {/if}
  {#if firewall && noneFound && !firewallOpen}
    <div class="actions">
      <button
        type="button"
        onclick={() => (firewallOpen = true)}
        data-server-discovery-firewall-open
        >防火壁の許可（UDP 5353）を確かめる</button
      >
    </div>
  {/if}
  {#if snapshot && snapshot.candidates.length > 0}
    <ul>
      {#each snapshot.candidates as candidate (candidate.instance)}
        {@const marks = candidateMarks(candidate, saved)}
        {@const unsupported = unsupportedText(candidate)}
        <li data-server-candidate={candidate.instance}>
          <div class="row">
            <span class="name" data-server-candidate-name
              >{candidateTitle(candidate)}</span
            >
            {#if marks.registered}<span
                class="mark"
                data-server-candidate-registered>登録済み</span
              >{/if}
            <button
              type="button"
              disabled={disabled || !candidate.url || !candidate.supported}
              onclick={() => candidate.url && onchoose(candidate.url)}
              data-server-candidate-choose>この URL を使う</button
            >
          </div>
          <p class="detail id">
            <span data-server-candidate-url
              >{candidate.url ?? "（URL にできるアドレスがありません）"}</span
            >
            ・serviceId
            <span data-server-candidate-service-id
              >{candidate.serviceId ?? "なし"}</span
            >{#if candidate.version}・版 {candidate.version}{/if}
          </p>
          {#if candidate.addresses.length > 1}
            <p class="detail id" data-server-candidate-addresses>
              ほかのアドレス: {candidate.addresses.slice(1).join(", ")}
            </p>
          {/if}
          {#if unsupported}<p class="warn" data-server-candidate-unsupported>
              {unsupported}
            </p>{/if}
          {#if candidate.duplicate}<p
              class="warn"
              data-server-candidate-duplicate
            >
              同じ ID の server が複数見えます（写した VM
              などの取り違えに注意）。
            </p>{/if}
          {#if marks.savedUrl}<p class="warn" data-server-candidate-url-changed>
              保存済みの URL（{marks.savedUrl}）と違います。変えるときは「この
              URL を使う」で URL
              の欄を書き換え、保存してください（自動では書き換えません）。
            </p>{/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#if firewall}
    <!-- 段階 2 D3: 端末は待ち受けないので、探索の答えを受ける UDP 5353 の 1 本だけ。 -->
    <details bind:open={firewallOpen} data-server-discovery-firewall>
      <summary>Windows の防火壁の許可（mDNS・UDP 5353）</summary>
      {#if firewallOpen}
        <FirewallPanel host={firewall} scope="terminal" />
      {/if}
    </details>
  {/if}
</section>

<style>
  .discovery {
    display: grid;
    gap: 0.4rem;
    padding: 0.5rem 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }
  h4 {
    margin: 0;
    font-size: 0.9rem;
  }
  ul {
    display: grid;
    gap: 0.4rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    gap: 0.15rem;
    padding-top: 0.4rem;
    border-top: 1px solid var(--banto-border);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .name {
    font-weight: 600;
    flex: 1;
  }
  .mark {
    font-size: 0.8rem;
    padding: 0 0.4rem;
    border: 1px solid var(--banto-border);
    border-radius: 999px;
    color: var(--banto-text-muted);
  }
  .detail {
    margin: 0;
    font-size: 0.85rem;
    color: var(--banto-text-muted);
  }
  .id {
    font-family: var(--banto-font-mono, monospace);
    word-break: break-all;
  }
  .warn {
    margin: 0;
    font-size: 0.85rem;
    color: var(--banto-danger, #b91c1c);
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
</style>
