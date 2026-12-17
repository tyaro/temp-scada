<script lang="ts">
  import { untrack } from "svelte";
  import FirewallPanel from "./FirewallPanel.svelte";
  import {
    LAN_OPERATIONAL,
    lanCertificateUnreadable,
    lanConnectUrl,
    lanAdvertiseText,
    lanDraftOf,
    lanErrorText,
    lanFromDraft,
    lanGuideText,
    lanListenIssueText,
    lanOutcome,
    lanOutcomeText,
    type LanDraft,
    type LanStatus,
    type ServerSettingsHost,
    type ServerStatusResponse,
  } from "./server-status";
  import { SERVER_SETTINGS_ADMIN_TEXT } from "./settings-permission";

  /**
   * server の端末の LAN の待ち受け（scada-server core 設計 §3 の 5・12、§5.1、
   * S9b-4b2）。待ち受けの URL・証明書の指紋・待ち受けられない理由を出す。Editor
   * （`settings` あり）では有効・アドレス・ポートを保存（すぐ効く）し、確かめてから
   * 証明書を作り直す。Runtime では表示だけ。
   *
   * 全インターフェースの待ち受けの URL（`https://0.0.0.0:8740`）は「待ち受け」と
   * して出し、別の端末に入れる接続先とは分ける（#497 オーナー）。
   */
  let {
    open,
    lan,
    phase,
    settings,
    allowed,
    onrefresh,
  }: {
    open: boolean;
    lan: LanStatus;
    phase: ServerStatusResponse["phase"] | undefined;
    settings?: ServerSettingsHost;
    /** 設定を変えてよい人か（初期設定ではログイン不要、運用では管理者）。 */
    allowed: boolean;
    onrefresh: () => void;
  } = $props();

  /** 下書き。開いてから最初の状態で作り、保存までは状態の変化で上書きしない。 */
  let draft = $state<LanDraft | null>(null);
  let saving = $state(false);
  let saveIssue = $state<string | null>(null);
  let savedText = $state<string | null>(null);
  let confirming = $state(false);
  let regenerating = $state(false);
  let regenerateIssue = $state<string | null>(null);
  let regenerated = $state<string | null>(null);
  /** 防火壁の欄を開いているか（開いたときだけ読む）。 */
  let firewallOpen = $state(false);

  const operational = $derived(phase === "operational");
  const locked = $derived(operational || !allowed);
  const connectUrl = $derived(lanConnectUrl(lan));
  const listening = $derived(lan.enabled && !!lan.url);
  const unreadable = $derived(lanCertificateUnreadable(lan));
  const advertiseText = $derived(lanAdvertiseText(lan));

  $effect(() => {
    if (open) {
      if (draft === null) untrack(() => (draft = lanDraftOf(lan)));
      return;
    }
    untrack(() => {
      draft = null;
      saveIssue = null;
      savedText = null;
      confirming = false;
      regenerateIssue = null;
      regenerated = null;
      firewallOpen = false;
    });
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!settings || !draft || saving) return;
    savedText = null;
    const built = lanFromDraft(draft);
    if ("issue" in built) {
      saveIssue = built.issue;
      return;
    }
    saving = true;
    saveIssue = null;
    try {
      const applied = await settings.setLan(built.setting);
      draft = lanDraftOf(built.setting);
      const outcome = lanOutcome(built.setting.enabled, applied);
      // 保存したが待ち受けていないことは誤りの見た目で出す（保存の誤りとは文で分ける）。
      if (outcome === "not_listening") saveIssue = lanOutcomeText(outcome);
      else savedText = lanOutcomeText(outcome);
    } catch (error) {
      saveIssue = lanErrorText("set", error);
    } finally {
      saving = false;
      onrefresh();
    }
  }

  async function regenerate() {
    if (!settings || regenerating) return;
    regenerating = true;
    regenerateIssue = null;
    try {
      regenerated = await settings.regenerateCertificate();
      confirming = false;
    } catch (error) {
      regenerateIssue = lanErrorText("regenerate", error);
    } finally {
      regenerating = false;
      onrefresh();
    }
  }
</script>

<section class="part" data-server-lan>
  <h3>LAN の待ち受け（他の端末への提供）</h3>
  <dl>
    <dt>状態</dt>
    <dd data-server-lan-state>
      {lan.enabled
        ? listening
          ? "有効（待ち受け中）"
          : "有効（待ち受けていない）"
        : "無効（この端末と loopback だけ）"}
    </dd>
    {#if advertiseText}
      <dt>mDNS の広告</dt>
      <dd data-server-lan-advertise data-state={lan.advertise?.state}>
        {advertiseText}
      </dd>
    {/if}
    {#if lan.url}
      <dt>待ち受け</dt>
      <dd class="id" data-server-lan-listen>{lan.url}</dd>
      {#if connectUrl}
        <dt>接続先の例</dt>
        <dd class="id" data-server-lan-connect>{connectUrl}</dd>
      {/if}
    {/if}
    {#if lan.enabled && lan.certificateFingerprint}
      <dt>証明書の指紋（SHA-256）</dt>
      <dd class="id fingerprint" data-server-lan-fingerprint>
        {lan.certificateFingerprint}
      </dd>
    {/if}
  </dl>
  {#if lan.listenError}
    <p class="notice" role="status" data-server-lan-listen-issue>
      {lanListenIssueText(lan)}
    </p>
    <p class="detail">{lan.listenError.message}</p>
  {/if}
  {#if lan.advertise?.message}
    <p class="detail" data-server-lan-advertise-detail>
      {lan.advertise.message}
    </p>
  {/if}
  {#if listening}
    <p class="detail" data-server-lan-guide>{lanGuideText(lan)}</p>
  {/if}

  {#if settings && draft}
    {#if operational}
      <p class="notice" role="status" data-server-lan-operational>
        {LAN_OPERATIONAL}
      </p>
    {:else if !allowed}
      <p class="notice" role="status" data-server-settings-admin>
        {SERVER_SETTINGS_ADMIN_TEXT}
      </p>
    {/if}
    <form class="lan-form" onsubmit={save} data-server-lan-form>
      <fieldset disabled={saving || locked}>
        <legend>LAN の設定（保存するとすぐ効きます）</legend>
        <label class="check"
          ><input
            type="checkbox"
            bind:checked={draft.enabled}
            data-server-lan-enabled
          />LAN で待ち受け、他の端末へ server を提供する</label
        >
        <div class="row">
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">アドレス</span><input
              class="banto-field-control id"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder="0.0.0.0"
              bind:value={draft.address}
              data-server-lan-address
            /></label
          >
          <label class="banto-field banto-field--stacked port"
            ><span class="banto-field-label">ポート</span><input
              class="banto-field-control id"
              type="text"
              inputmode="numeric"
              autocomplete="off"
              placeholder="8740"
              bind:value={draft.port}
              data-server-lan-port
            /></label
          >
        </div>
        <p class="detail">
          0.0.0.0
          はこの計算機のすべてのアドレスで待ちます。待ち受けを止めたり、アドレス・ポートを変えたりすると、つながっている他の端末は切れます。
        </p>
      </fieldset>
      {#if saveIssue}<p class="notice" role="alert" data-server-lan-save-issue>
          {saveIssue}
        </p>{/if}
      {#if savedText}<p role="status" data-server-lan-saved>
          {savedText}
        </p>{/if}
      <div class="actions">
        <button type="submit" disabled={saving || locked} data-server-lan-save
          >{saving ? "保存しています…" : "LAN の設定を保存"}</button
        >
      </div>
    </form>

    {#if lan.enabled && (lan.certificateFingerprint || unreadable) && !locked}
      {#if regenerated}
        <p role="status" data-server-lan-regenerated>
          証明書を作り直しました。新しい指紋を各端末の接続の設定に入れ直してください。
        </p>
        <p class="id fingerprint" data-server-lan-new-fingerprint>
          {regenerated}
        </p>
      {/if}
      {#if confirming}
        <div class="confirm" data-server-lan-regenerate-confirm>
          <p>
            作り直すと、今つながっている他の端末はすべて切れ、各端末で承認で登録し直すまで接続しません。取り消せません。
          </p>
          {#if regenerateIssue}<p class="notice" role="alert">
              {regenerateIssue}
            </p>{/if}
          <div class="actions">
            <button
              type="button"
              class="danger"
              disabled={regenerating}
              onclick={() => void regenerate()}
              data-server-lan-regenerate-yes>作り直す</button
            >
            <button
              type="button"
              disabled={regenerating}
              onclick={() => {
                confirming = false;
                regenerateIssue = null;
              }}>やめる</button
            >
          </div>
        </div>
      {:else}
        <div class="actions">
          <button
            type="button"
            onclick={() => {
              confirming = true;
              regenerateIssue = null;
            }}
            data-server-lan-regenerate>証明書を作り直す</button
          >
        </div>
      {/if}
    {/if}
  {/if}

  {#if settings?.firewall}
    <!-- 段階 2 D3: LAN が無効でも見られる。開いたときだけ読む。 -->
    <details bind:open={firewallOpen} data-server-firewall>
      <summary>Windows の防火壁の許可（TCP の待ち受けと mDNS）</summary>
      {#if firewallOpen}
        <FirewallPanel host={settings.firewall} scope="server" />
      {/if}
    </details>
  {/if}
</section>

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
  .id {
    font-family: var(--banto-font-mono, monospace);
  }
  .fingerprint {
    margin: 0;
    font-size: 0.8rem;
    overflow-wrap: anywhere;
    user-select: all;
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
  .actions {
    display: flex;
    gap: 0.5rem;
  }
  .lan-form {
    display: grid;
    gap: 0.5rem;
  }
  fieldset {
    display: grid;
    gap: 0.4rem;
    margin: 0;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  .check {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
  }
  .row {
    display: grid;
    grid-template-columns: 1fr 8rem;
    gap: 0.5rem;
  }
  .confirm {
    display: grid;
    gap: 0.4rem;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  .confirm p {
    margin: 0;
  }
  .danger {
    color: var(--banto-danger, #b91c1c);
  }
</style>
