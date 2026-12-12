<script lang="ts">
  import type { TerminalInfo, ServerSettingsHost } from "./server-status";
  let {
    terminals,
    preview,
  }: {
    terminals: TerminalInfo[] | null;
    preview: NonNullable<ServerSettingsHost["previewIdentity"]>;
  } = $props();
  const fields = {
    origin: "Hub の HTTPS URL",
    issuer: "発行元 ID（iss）",
    audience: "参加先 ID（scada:…）",
    certificatePem: "TLS 証明書（PEM）",
    publicKey: "発行元の公開鍵（16 進数）",
    signedKeys: "署名付き鍵一覧",
  };
  const names = Object.keys(fields) as (keyof typeof fields)[];
  let draft = $state({
    origin: "",
    issuer: "",
    audience: "",
    certificatePem: "",
    publicKey: "",
    signedKeys: "",
    viewerTerminals: [] as string[],
  });
  let tlsPin = $state(""),
    keyPin = $state(""),
    source = $state(""),
    issue = $state(""),
    busy = $state(false);
  const active = $derived(
    terminals?.filter((t) => t.revokedAtMs == null) ?? [],
  );
  const missing = $derived(
    draft.viewerTerminals.filter((id) => !active.some((t) => t.id === id)),
  );
  const payload = $derived(JSON.stringify(draft));
  const revision = $derived(JSON.stringify([payload, tlsPin, keyPin]));
  let result = $state<{
    revision: string;
    json: string;
    account: string;
  } | null>(null);
  function load() {
    issue = "";
    result = null;
    try {
      const data = JSON.parse(source);
      if (
        !names.every((k) => typeof data[k] === "string") ||
        Object.keys(data).length !== names.length + 1 ||
        !Array.isArray(data.viewerTerminals) ||
        !data.viewerTerminals.every((id: unknown) => typeof id === "string")
      )
        throw Error();
      draft = data;
      source = "";
      tlsPin = "";
      keyPin = "";
    } catch {
      issue = "参加設定の形式を確認してください。";
    }
  }
  async function verify() {
    busy = true;
    issue = "";
    result = null;
    const submitted = revision;
    try {
      const verified = await preview(payload, tlsPin.trim(), keyPin.trim());
      result = { ...verified, revision: submitted };
    } catch {
      issue =
        "検証できません。Hub の URL、発行元、参加先、署名、指紋、端末の登録状態を確認してください。";
    } finally {
      busy = false;
    }
  }
</script>

<details>
  <summary>共通認証の参加設定を作成・更新</summary>
  <p>
    公開情報だけを入力してください。アプリの秘密やパスワードは入力しないでください。稼働中の設定は変わりません。
  </p>
  <fieldset disabled={busy}>
    <legend>Hub の公開情報</legend>
    <details>
      <summary>既存の設定を読み込む</summary>
      <label
        >scada-identity.json の内容<textarea
          bind:value={source}
          maxlength="131072"></textarea></label
      >
      <button type="button" onclick={load} disabled={!source}
        >入力欄に反映</button
      >
    </details>
    {#each names as name}
      <label
        >{fields[name]}
        {#if name === "certificatePem" || name === "signedKeys"}<textarea
            bind:value={draft[name]}
            spellcheck="false"></textarea>
        {:else}<input bind:value={draft[name]} spellcheck="false" />{/if}
      </label>
    {/each}
  </fieldset>
  <fieldset disabled={busy}>
    <legend>旧版の閲覧者ログインを許可する端末</legend>
    <p>
      新版 Runtime ではサーバー機と接続中の有効な登録端末すべてで ACK
      できます。未ログインの ACK は端末名で記録します。この一覧で新版の ACK
      は制限できません。
    </p>
    {#each active as t (t.id)}
      <label
        ><input
          type="checkbox"
          bind:group={draft.viewerTerminals}
          value={t.id}
        />
        {t.name}（{t.id}）</label
      >
    {:else}<p>有効な登録端末はありません。</p>{/each}
    {#if missing.length}
      <p role="alert">登録を確認できない端末があります。{missing.join("、")}</p>
      <button
        type="button"
        disabled={!terminals}
        onclick={() =>
          (draft.viewerTerminals = draft.viewerTerminals.filter(
            (id) => !missing.includes(id),
          ))}>確認できない端末を外す</button
      >
    {/if}
  </fieldset>
  <fieldset disabled={busy}>
    <legend>Hub 側で別途確認した指紋（SHA-256）</legend>
    <label>TLS 証明書の指紋<input bind:value={tlsPin} /></label>
    <label>公開鍵の指紋<input bind:value={keyPin} /></label>
    <button
      type="button"
      disabled={!terminals ||
        !!missing.length ||
        !tlsPin.trim() ||
        !keyPin.trim() ||
        names.some((k) => !draft[k].trim())}
      onclick={verify}>参加設定を検証</button
    >
  </fieldset>
  {#if issue}<p role="alert">{issue}</p>{/if}
  {#if terminals && !missing.length && result?.revision === revision}
    <p role="status">
      検証済みの内容を
      UTF-8（BOM・末尾改行なし）で保存してください。資格情報の登録と配備は別途必要です。
    </p>
    <label
      >scada-identity.json（検証済み）<textarea readonly value={result.json}
      ></textarea></label
    >
    <label
      >資格情報のアカウント名<input readonly value={result.account} /></label
    >
  {/if}
</details>

<style>
  details {
    border-top: 1px solid var(--banto-border);
    padding-block: 12px;
    overflow-wrap: anywhere;
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  fieldset {
    min-width: 0;
    margin: 12px 0;
    border: 1px solid var(--banto-border);
  }
  label {
    display: block;
    margin: 8px 0;
  }
  input:not([type="checkbox"]),
  textarea {
    display: block;
    box-sizing: border-box;
    width: 100%;
    font: inherit;
    color: inherit;
    background: var(--banto-surface);
    border: 1px solid var(--banto-border);
    padding: 5px;
  }
  [role="alert"] {
    color: var(--banto-danger, #b91c1c);
  }
</style>
