<script lang="ts">
  import { onMount } from "svelte";
  import {
    firewallPortText,
    firewallProfilesText,
    firewallRemoteText,
    firewallRulePurpose,
    firewallRulesFor,
    firewallRuleTitle,
    firewallRemoveGuard,
    firewallRuleWarnings,
    firewallStatusText,
    type FirewallHost,
    type FirewallInfo,
    type FirewallRuleStatus,
    type FirewallScope,
  } from "./firewall";
  import { settingErrorText } from "./server-status";

  /**
   * 段階 2 D3（scada-server と端末のつなぎ方 §4.5）: 防火壁の許可に要る情報・管理者の
   * PowerShell（追加と削除）・規則の有無（読むだけ）。アプリは防火壁を変えない。
   * 開いたときだけ置き、置いたときに読む（規則の読み取りは PowerShell を起こすため）。
   */
  let { host, scope }: { host: FirewallHost; scope: FirewallScope } = $props();

  let info = $state.raw<FirewallInfo | null>(null);
  let infoIssue = $state<string | null>(null);
  let statuses = $state.raw<FirewallRuleStatus[] | null>(null);
  let statusIssue = $state<string | null>(null);
  let reading = $state(false);
  let copied = $state<string | null>(null);
  let copyIssue = $state<string | null>(null);
  let alive = true;
  let generation = 0;

  const rules = $derived(info ? firewallRulesFor(info, scope) : []);

  async function readStatus() {
    const mine = ++generation;
    reading = true;
    statusIssue = null;
    statuses = null;
    try {
      const next = await host.status();
      if (alive && mine === generation) statuses = next;
    } catch (error) {
      if (alive && mine === generation) statusIssue = settingErrorText(error);
    } finally {
      if (alive && mine === generation) reading = false;
    }
  }

  async function copy(key: string, text: string) {
    copied = null;
    copyIssue = null;
    try {
      await navigator.clipboard.writeText(text);
      if (alive) copied = key;
    } catch {
      if (alive) copyIssue = "コピーできません。命令を選んで写してください。";
    }
  }

  onMount(() => {
    void (async () => {
      try {
        const next = await host.info();
        if (alive) info = next;
      } catch (error) {
        if (alive) infoIssue = settingErrorText(error);
      }
    })();
    void readStatus();
    return () => {
      alive = false;
    };
  });
</script>

<div class="firewall" data-firewall-panel={scope}>
  <p class="detail">
    アプリは防火壁を変えません。許可するときは、下の命令を「管理者として実行」した
    PowerShell
    に貼り付けて実行してください。消すときも同じです（削除の命令は実行時に規則の中身を読み、このアプリが作った規則と全項目が一致したときだけ消します。競合・読めないときは画面から出しません）。
  </p>
  {#if infoIssue}<p class="notice" role="alert" data-firewall-info-issue>
      {infoIssue}
    </p>{/if}
  {#if info && !info.windows}
    <p class="notice" data-firewall-not-windows>
      Windows の防火壁の案内です。この計算機は Windows ではありません。
    </p>
  {/if}
  {#if info && info.rules.length === 0}
    <p class="notice" data-firewall-no-rules>
      アプリの識別子（{info.identifier}）から規則の名前を作れません。
    </p>
  {/if}
  {#if statusIssue}<p class="notice" role="alert" data-firewall-status-issue>
      規則の有無を確かめられません（{statusIssue}）。
    </p>{/if}
  {#each rules as rule (rule.kind)}
    {@const status = statuses?.find((s) => s.kind === rule.kind) ?? null}
    <section class="rule" data-firewall-rule={rule.kind}>
      <h4>{firewallRuleTitle(rule.kind)}</h4>
      <p class="detail">{firewallRulePurpose(rule.kind)}</p>
      <p
        class="state"
        role="status"
        data-firewall-rule-state={status?.state ??
          (statusIssue ? "unknown" : "reading")}
      >
        {statusIssue ? "確かめられません。" : firewallStatusText(status)}
      </p>
      <dl>
        <dt>名前</dt>
        <dd class="id" data-firewall-rule-name>{rule.name}</dd>
        <dt>グループ</dt>
        <dd class="id">{rule.group}</dd>
        <dt>向き・動作</dt>
        <dd>受信・許可</dd>
        <dt>プログラム</dt>
        <dd class="id" data-firewall-rule-program>
          {rule.program ?? "分かりません（追加の命令は出せません）"}
        </dd>
        <dt>プロトコル</dt>
        <dd>{rule.protocol}</dd>
        <dt>ポート</dt>
        <dd data-firewall-rule-port>{firewallPortText(rule)}</dd>
        <dt>網の種類</dt>
        <dd data-firewall-rule-profiles>{firewallProfilesText(rule)}</dd>
        <dt>接続元</dt>
        <dd>{firewallRemoteText(rule)}</dd>
      </dl>
      {#each firewallRuleWarnings(rule) as warning (warning)}
        <p class="warn" data-firewall-rule-warning>{warning}</p>
      {/each}
      {#if rule.addCommand}
        <div class="command">
          <span class="label">追加（管理者の PowerShell）</span>
          <pre class="id" data-firewall-add-command>{rule.addCommand}</pre>
          <button
            type="button"
            onclick={() => void copy(`${rule.kind}:add`, rule.addCommand!)}
            data-firewall-copy-add>追加の命令をコピー</button
          >
          {#if copied === `${rule.kind}:add`}<span
              role="status"
              data-firewall-copied>コピーしました</span
            >{/if}
        </div>
      {/if}
      {#if rule.removeCommand}
        {@const guard = firewallRemoveGuard(status, statusIssue !== null)}
        <div class="command">
          <span class="label">削除（管理者の PowerShell）</span>
          {#if guard.allowed}
            <pre
              class="id"
              data-firewall-remove-command>{rule.removeCommand}</pre>
          {/if}
          <button
            type="button"
            disabled={!guard.allowed}
            onclick={() =>
              void copy(`${rule.kind}:remove`, rule.removeCommand!)}
            data-firewall-copy-remove>削除の命令をコピー</button
          >
          {#if guard.reason}<p class="detail" data-firewall-remove-blocked>
              {guard.reason}
            </p>{/if}
          {#if copied === `${rule.kind}:remove`}<span
              role="status"
              data-firewall-copied>コピーしました</span
            >{/if}
        </div>
      {/if}
    </section>
  {/each}
  {#if copyIssue}<p class="notice" role="alert" data-firewall-copy-issue>
      {copyIssue}
    </p>{/if}
  <div class="actions">
    <button
      type="button"
      disabled={reading}
      onclick={() => void readStatus()}
      data-firewall-reread
      >{reading ? "確かめています…" : "規則の有無を確かめ直す"}</button
    >
  </div>
</div>

<style>
  .firewall {
    display: grid;
    gap: 0.5rem;
  }
  .rule {
    display: grid;
    gap: 0.35rem;
    padding-top: 0.4rem;
    border-top: 1px solid var(--banto-border);
  }
  h4 {
    margin: 0;
    font-size: 0.9rem;
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.2rem 0.75rem;
    margin: 0;
    font-size: 0.85rem;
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
  .detail {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
  }
  .state {
    margin: 0;
    font-size: 0.9rem;
  }
  .warn {
    margin: 0;
    font-size: 0.85rem;
    color: var(--banto-warning, #b45309);
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .command {
    display: grid;
    gap: 0.25rem;
    justify-items: start;
  }
  .label {
    font-size: 0.8rem;
    color: var(--banto-text-muted);
  }
  pre {
    margin: 0;
    width: 100%;
    box-sizing: border-box;
    padding: 0.35rem 0.5rem;
    font-size: 0.75rem;
    white-space: pre-wrap;
    word-break: break-all;
    user-select: all;
    border: 1px solid var(--banto-border);
    background: var(--banto-surface);
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
</style>
