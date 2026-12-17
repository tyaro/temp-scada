<script lang="ts">
  /**
   * 共有の端末の、この端末の管理者の確認の欄
   * （docs/design/runtime/server-settings-permission.md §4）。server に届かずログイン
   * できないときだけ使える。使えるかは host が操作の直前に server へ照会して決めるので、
   * ここでは入力を受けるだけ。
   */
  let {
    username = $bindable(),
    password = $bindable(),
    disabled = false,
  }: {
    username: string;
    password: string;
    disabled?: boolean;
  } = $props();

  /** Enter で親のフォームを保存しない（申し込みのための確認を保存で使わせない）。 */
  function keepEnter(event: KeyboardEvent) {
    if (event.key === "Enter") event.preventDefault();
  }
</script>

<fieldset {disabled} data-server-recovery>
  <legend>server に届かずログインできないとき</legend>
  <p class="detail">
    この端末で運用へ移したときの管理者の名前とパスワードを入れると、接続先の保存か登録の申し込みを
    1 回だけ行えます。ログインはしません。Hub の利用者ではありません。
  </p>
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">この端末の管理者の名前</span><input
      class="banto-field-control"
      type="text"
      autocomplete="off"
      spellcheck="false"
      bind:value={username}
      onkeydown={keepEnter}
      data-server-recovery-name
    /></label
  >
  <label class="banto-field banto-field--stacked"
    ><span class="banto-field-label">パスワード</span><input
      class="banto-field-control"
      type="password"
      autocomplete="off"
      bind:value={password}
      onkeydown={keepEnter}
      data-server-recovery-password
    /></label
  >
</fieldset>

<style>
  fieldset {
    display: grid;
    gap: 0.5rem;
    margin: 0;
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--banto-border);
  }
  .detail {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
  }
</style>
