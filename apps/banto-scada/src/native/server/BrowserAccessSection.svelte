<script lang="ts">
  import { untrack } from "svelte";
  import { encode } from "uqr";
  import {
    BROWSER_CA_ACCEPTANCE,
    BROWSER_CA_OPERATIONAL,
    browserCaErrorText,
    browserCaExportIssueText,
    browserCaExpiryText,
    browserNameIssueText,
    type LanStatus,
    type ServerSettingsHost,
  } from "./server-status";

  /**
   * ブラウザ運転端末の案内（端末の接続の設計 §6「運用向け TLS」）。開く URL と、
   * ブラウザの PC に入れる認証局の証明書の指紋・期限を出す。Editor（`settings`
   * あり）では証明書を保存し、確かめてから認証局を作り直す。鍵は host から出ない。
   */
  let {
    open,
    lan,
    operational,
    settings,
    allowed,
    onrefresh,
  }: {
    open: boolean;
    lan: LanStatus;
    operational: boolean;
    settings?: ServerSettingsHost;
    /** 認証局を作り直してよい人か。証明書の保存は誰でもできる。 */
    allowed: boolean;
    onrefresh: () => void;
  } = $props();

  let busy = $state(false);
  let confirming = $state(false);
  let issue = $state<string | null>(null);
  let exported = $state<{ fileName: string; caFingerprint: string } | null>(
    null,
  );
  let regenerated = $state(false);

  const browser = $derived(lan.browser);
  /** QR の黒い升を 1 つの path にまとめる。余白 4 升は規格の最小。 */
  const qr = $derived.by(() => {
    if (!browser?.url) return null;
    const { data, size } = encode(browser.url, { ecc: "M", border: 4 });
    const path = data
      .flatMap((row, y) =>
        row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : "")),
      )
      .join("");
    return { path, size };
  });
  const nameIssue = $derived(browserNameIssueText(lan));
  const expiry = $derived(browserCaExpiryText(browser?.caNotAfter, Date.now()));

  $effect(() => {
    if (open) return;
    untrack(() => {
      confirming = false;
      issue = null;
      exported = null;
      regenerated = false;
    });
  });

  async function exportCertificate() {
    if (!settings?.exportBrowserCa || busy) return;
    busy = true;
    issue = null;
    exported = null;
    try {
      const answer = await settings.exportBrowserCa();
      if (answer.status === "saved") exported = answer;
      issue = browserCaExportIssueText(answer);
      if (answer.status === "changed") onrefresh();
    } catch (error) {
      issue = browserCaErrorText("export", error);
    } finally {
      busy = false;
    }
  }

  async function regenerate() {
    if (!settings?.regenerateBrowserCa || busy) return;
    busy = true;
    issue = null;
    try {
      await settings.regenerateBrowserCa();
      confirming = false;
      // 前に保存したファイルは古い認証局のもの。
      exported = null;
      regenerated = true;
    } catch (error) {
      issue = browserCaErrorText("regenerate", error);
    } finally {
      busy = false;
      onrefresh();
    }
  }
</script>

{#if browser}
  <section class="part" data-server-browser-access>
    <h3>ブラウザ運転端末の接続</h3>
    <!-- 導入の手順より先に置く。認証局を使えない間も、入れた証明書は PC に残る。 -->
    <p class="notice" data-server-browser-ca-acceptance>
      {BROWSER_CA_ACCEPTANCE}
    </p>
    {#if browser.error}
      <p class="notice" role="status" data-server-browser-ca-issue>
        ブラウザ用の認証局を使えません（{browser.error
          .code}）。ブラウザからは安全に接続できません。ほかの端末の接続には影響しません。認証局を作り直すと、新しい証明書を各ブラウザの
        PC に入れ直す必要があります。
      </p>
      <p class="detail">{browser.error.message}</p>
    {:else}
      <dl>
        {#if browser.url}
          <dt>開く URL</dt>
          <dd class="id" data-server-browser-url>{browser.url}</dd>
        {/if}
        <dt>認証局の指紋（SHA-256）</dt>
        <dd class="id fingerprint" data-server-browser-ca-fingerprint>
          {browser.caFingerprint}
        </dd>
        {#if expiry}
          <dt>認証局の期限</dt>
          <dd data-server-browser-ca-expiry data-soon={expiry.soon}>
            {expiry.text}
          </dd>
        {/if}
      </dl>
      {#if qr}
        <svg
          class="qr"
          viewBox={`0 0 ${qr.size} ${qr.size}`}
          role="img"
          aria-label="開く URL の QR コード"
          shape-rendering="crispEdges"
          data-server-browser-qr
        >
          <path d={`M0 0h${qr.size}v${qr.size}h-${qr.size}z`} fill="#fff" />
          <path d={qr.path} fill="#000" />
        </svg>
      {/if}
      {#if nameIssue}
        <p class="notice" role="status" data-server-browser-name-issue>
          {nameIssue}
        </p>
      {/if}
      <ol>
        <li>認証局の証明書を保存し、上の条件を確かめた PC へ運びます。</li>
        <li>
          その PC の PowerShell で <code>Get-FileHash &lt;ファイル&gt;</code>
          を実行し、上の指紋と同じことを確かめます（区切りの「:」は出ません）。これは受け取ったファイルが同じことの確認で、上の条件の代わりにはなりません。
        </li>
        <li>
          条件を確かめた信頼ストアに証明書を入れます（Windows
          では「信頼されたルート証明機関」。PC ごとに 1 回）。
        </li>
        <li>
          {browser.url
            ? "上の URL を開きます。IP アドレスでは開けません。"
            : "LAN の待ち受けを始めると、ここに開く URL が出ます。今はブラウザから接続できません。"}
        </li>
      </ol>
      <p class="detail">
        証明書の警告が出たら、先へ進まず接続をやめてください。本物の server
        かどうかはブラウザの証明書の検証で確かめます。登録のときに見比べる番号は、申し込みの取り違えを防ぐためのものです。
      </p>
    {/if}

    {#if operational}
      <p class="detail" data-server-browser-ca-operational>
        {BROWSER_CA_OPERATIONAL}
      </p>
    {:else if settings?.regenerateBrowserCa && !allowed}
      <p class="detail" data-server-browser-ca-admin>
        認証局を作り直せるのは管理者だけです。証明書の保存は、ログインしなくてもできます。
      </p>
    {/if}
    {#if issue}
      <p class="notice" role="alert" data-server-browser-ca-error>{issue}</p>
    {/if}
    {#if exported}
      <p role="status" data-server-browser-ca-exported>
        「{exported.fileName}」に保存しました。保存した証明書の指紋:
        <span class="id fingerprint">{exported.caFingerprint}</span>
      </p>
    {/if}
    {#if regenerated}
      <p role="status" data-server-browser-ca-regenerated>
        認証局を作り直しました。新しい証明書を保存し、各ブラウザの PC
        に入れ直してください。古い証明書はブラウザの PC から削除してください。
      </p>
    {/if}

    {#if settings?.exportBrowserCa && settings.regenerateBrowserCa}
      {#if confirming}
        <div class="confirm" data-server-browser-ca-confirm>
          <p>
            作り直すと、LAN の接続がすべて切れます。ブラウザは、各 PC
            に新しい証明書を入れ直すまで接続できません。ブラウザ以外の端末は自動でつなぎ直します。取り消せません。
          </p>
          <div class="actions">
            <button
              type="button"
              class="danger"
              disabled={busy || !allowed}
              onclick={() => void regenerate()}
              data-server-browser-ca-regenerate-yes>認証局を作り直す</button
            >
            <button
              type="button"
              disabled={busy}
              onclick={() => {
                confirming = false;
                issue = null;
              }}>やめる</button
            >
          </div>
        </div>
      {:else}
        <div class="actions">
          {#if !browser.error}
            <button
              type="button"
              disabled={busy}
              onclick={() => void exportCertificate()}
              data-server-browser-ca-export>認証局の証明書を保存…</button
            >
          {/if}
          {#if !operational && allowed}
            <button
              type="button"
              disabled={busy}
              onclick={() => {
                confirming = true;
                issue = null;
                regenerated = false;
              }}
              data-server-browser-ca-regenerate>認証局を作り直す…</button
            >
          {/if}
        </div>
      {/if}
    {/if}
  </section>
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
  .qr {
    width: 11rem;
    height: 11rem;
  }
  dd[data-soon="true"] {
    font-weight: 600;
  }
  ol {
    margin: 0;
    padding-left: 1.5rem;
    font-size: 0.9rem;
  }
  p {
    margin: 0;
  }
  .id,
  code {
    font-family: var(--banto-font-mono, monospace);
    user-select: all;
  }
  .fingerprint {
    font-size: 0.8rem;
    overflow-wrap: anywhere;
  }
  .notice {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .detail {
    color: var(--banto-text-muted);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
  .confirm {
    display: grid;
    gap: 0.4rem;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  .danger {
    color: var(--banto-danger, #b91c1c);
  }
</style>
