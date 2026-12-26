<script lang="ts">
  import {
    ALARM_CLASS_ACK_MODES,
    classDefaultsPending,
    sameAlarmKey,
    usesAlarmLabel,
    type AlarmLabelEdit,
    type AlarmLabelTarget,
  } from "../alarm-labels";
  import {
    ALARM_SEVERITIES,
    type AlarmClass,
    type AlarmTable,
  } from "../alarms";
  import type { EditCommand } from "../editor";
  import type { Project } from "../project";
  import type { createDraftGuard } from "./drafts.svelte";
  import {
    ALARM_KEY_PATTERN,
    type AlarmLabelFormTarget,
  } from "./forms/alarm-label-form";

  /**
   * 警報の種別・表・区分の項目（#480 L3、docs/design/runtime/alarm-labels.md §4・§5）。
   * 名前と追加はフォーム、ほかは選んだときに確定する。
   */
  let {
    project,
    generation,
    drafts,
    disabled,
    settled,
    oncommand,
    onsubmit,
  }: {
    project: Project;
    generation: number;
    drafts: ReturnType<typeof createDraftGuard>;
    disabled: boolean;
    /** 未適用の入力を片付けてから行う。 */
    settled: (run: () => void) => void;
    oncommand: (command: EditCommand) => boolean;
    onsubmit: (event: SubmitEvent) => void;
  } = $props();

  const alarms = $derived(project.alarms);
  const definitions = $derived(alarms?.definitions ?? []);
  const classes = $derived(alarms?.classes ?? []);
  const labelKeys = $derived(alarms?.labelKeys ?? []);
  const tables = $derived(alarms?.tables ?? []);
  const activeClasses = $derived(classes.filter((row) => !row.retired));
  let open = $state(false);
  const translationLocale = $derived(
    project.localization?.defaultLocale === "en" ? "ja" : "en",
  );
  const translationLanguage = $derived(
    translationLocale === "ja" ? "日本語" : "英語",
  );
  /** 同じ訳を持つ、ほかの項目。断らずに知らせる（警報の名前と同じ扱い）。 */
  const sameTranslation = <
    T extends Pick<AlarmClass, "name" | "nameTranslations">,
  >(
    rows: readonly T[],
    row: T,
  ) => {
    const name = row.nameTranslations?.[translationLocale];
    return name
      ? rows.filter(
          (other) =>
            other !== row &&
            other.nameTranslations?.[translationLocale] === name,
        )
      : [];
  };

  const run = (value: AlarmLabelEdit) =>
    oncommand({ type: "edit-alarm-labels", edit: value });
  const edit = (value: AlarmLabelEdit) => settled(() => run(value));
  // 未適用の名前を確定した後の行に、変える欄だけを重ねる。先に行を写しておくと、
  // 確定した名前を古い名前で上書きしてしまう（#709 レビュー）。
  function patchClass(key: string, patch: Partial<AlarmClass>) {
    settled(() => {
      const row = classes.find((row) => row.key === key);
      if (!row) return;
      const next = { ...row, ...patch };
      // 出すのが既定で、そのときは欄を持たない。
      if (next.banner !== false) delete next.banner;
      run({ op: "update-class", row: next });
    });
  }
  function patchTable(
    id: string,
    patch: (row: AlarmTable) => Partial<AlarmTable>,
  ) {
    settled(() => {
      const row = tables.find((row) => row.id === id);
      if (row) run({ op: "update-table", row: { ...row, ...patch(row) } });
    });
  }
  /** 選択欄は Project から描き直す。適用されなければ元の表示へ戻す。 */
  function choose(
    event: Event & { currentTarget: HTMLSelectElement },
    before: string,
    change: (value: string) => void,
  ) {
    const value = event.currentTarget.value;
    event.currentTarget.value = before;
    change(value);
  }
  function carry(
    event: Event & { currentTarget: HTMLInputElement },
    id: string,
    key: string,
  ) {
    const on = event.currentTarget.checked;
    event.currentTarget.checked = !on;
    patchTable(id, (row) => ({
      classes: activeClasses
        .map((item) => item.key)
        .filter((item) => (item === key ? on : row.classes.includes(item))),
    }));
  }

  /** 確かめてから行う操作。件数は、示している間の編集にも合わせる。 */
  let asked = $state.raw<{
    op: "retire" | "restore" | "delete" | "apply-class";
    target: AlarmLabelTarget;
    key: string;
  } | null>(null);
  const question = $derived.by(() => {
    if (!asked) return null;
    const { op, target, key } = asked;
    const row = (target === "class" ? classes : labelKeys).find(
      (row) => row.key === key,
    );
    // 確かめている間に、元に戻すなどで状態が変わったら聞くのをやめる。
    if (!row || !!row.retired !== (op === "restore" || op === "delete"))
      return null;
    const used = definitions.filter((definition) =>
      usesAlarmLabel(definition, target, key),
    ).length;
    const what = `${target === "class" ? "種別" : "区分"}「${row.name}」`;
    switch (op) {
      case "retire":
        return {
          text: `${what}を使わないようにします。${used} 件の警報${target === "class" ? "と、表" : ""}から外れます。後で戻しても、外れた値は戻りません（「元に戻す」では戻ります）。${target === "class" ? "警報の重要度と ACK は変わりません。" : ""}`,
          button: "使わないようにする",
        };
      case "restore":
        return {
          text: `キー「${key}」は、使わない${what}のものです。新しく足さずに、${what}を戻しますか。`,
          button: "戻す",
        };
      case "delete":
        return {
          text: `${what}を完全に消します。警報サーバーへ適用したことがあると、過去の履歴をこの名前で探せなくなります。`,
          button: "完全に消す",
        };
      case "apply-class": {
        const pending = classDefaultsPending(
          definitions,
          classes.find((row) => row.key === key)!,
        );
        return {
          text: `${what}の標準と違う ${pending} 件の警報に、重要度と ACK を当てます。しきい値の警報は ACK だけが変わります。`,
          button: `${pending} 件に当てる`,
        };
      }
    }
  });
  /** 確かめている間に件数などが変わり、示した内容と違ったときの案内。 */
  let changed = $state(false);
  /** 未適用の入力を確定してから、その後の件数で聞く。 */
  function ask(request: NonNullable<typeof asked>) {
    settled(() => {
      changed = false;
      asked = request;
    });
  }
  function answer() {
    const before = question?.text;
    settled(() => {
      const request = asked;
      if (!request || !question) {
        asked = null;
        return;
      }
      changed = question.text !== before;
      if (changed) return;
      asked = null;
      const { op, target, key } = request;
      run(op === "apply-class" ? { op, key } : { op, target, key });
    });
  }

  /** 長い一覧の下から聞いたときも、確認の欄を見せる。 */
  const shown = (element: HTMLElement) =>
    element.scrollIntoView({ block: "nearest" });

  // IME の変換中は、確定の Enter や submit で適用しない（警報の詳細フォームと同じ保護）。
  let composing = false;
  function key(event: KeyboardEvent) {
    if (
      event.key === "Enter" &&
      (event.isComposing || event.keyCode === 229 || composing)
    )
      event.preventDefault();
  }
  function submit(event: SubmitEvent) {
    if (composing) event.preventDefault();
    else onsubmit(event);
  }
  /** 「使わない」項目と同じキーは足さず、前の項目を戻すか聞く。 */
  function add(event: SubmitEvent, target: AlarmLabelFormTarget) {
    if (target !== "table" && !composing) {
      const form = event.currentTarget as HTMLFormElement;
      const input = form.elements.namedItem("key") as HTMLInputElement;
      const old = sameAlarmKey(
        target === "class" ? classes : labelKeys,
        input.value.trim(),
      );
      if (old?.retired) {
        event.preventDefault();
        form.reset();
        drafts.submitted(form);
        changed = false;
        asked = { op: "restore", target, key: old.key };
        return;
      }
    }
    submit(event);
  }
</script>

{#snippet nameForm(
  target: AlarmLabelFormTarget,
  id: string,
  row: Pick<AlarmClass, "name" | "nameTranslations">,
  rows: readonly Pick<AlarmClass, "name" | "nameTranslations">[],
  label: string,
)}
  {@const same = sameTranslation(rows, row)}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions (IME確定をsubmitへ流さない) -->
  <form
    class="names"
    use:drafts.track={{
      name: row.name,
      translatedName: row.nameTranslations?.[translationLocale] ?? "",
    }}
    data-editor-form="alarm-label-name"
    data-target={target}
    data-key={id}
    aria-label={`${label}「${row.name}」の名前`}
    onsubmit={submit}
    onkeydown={key}
    oncompositionstart={() => (composing = true)}
    oncompositionend={() => (composing = false)}
  >
    <input
      name="name"
      aria-label={`${label}の名前`}
      required
      maxlength="64"
      {disabled}
    />
    <input
      name="translatedName"
      aria-label={`${label}の訳（${translationLanguage}）`}
      placeholder={`訳（${translationLanguage}）`}
      lang={translationLocale}
      maxlength="64"
      {disabled}
    />
    <!-- 欄が 2 つあると、確定のボタンが無ければ Enter で適用できない。 -->
    <button type="submit" hidden {disabled}>適用</button>
    {#if same.length}
      <p class="hint" data-alarm-same-translation>
        {same.map(({ name }) => `「${name}」`).join("")}も同じ訳です。
      </p>
    {/if}
  </form>
{/snippet}

{#snippet addForm(target: AlarmLabelFormTarget, label: string, count: number)}
  <!-- 足した後は空の欄に作り直す。 -->
  {#key `${generation}:${count}`}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (IME確定をsubmitへ流さない) -->
    <form
      class="add"
      use:drafts.track={{ key: "", name: "" }}
      data-editor-form="alarm-label-add"
      data-explicit-apply
      data-target={target}
      aria-label={`${label}の追加`}
      onsubmit={(event) => add(event, target)}
      onkeydown={key}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
    >
      {#if target !== "table"}
        <label
          >キー<input
            name="key"
            aria-label={`追加する${label}のキー`}
            required
            maxlength="32"
            pattern={ALARM_KEY_PATTERN}
            title="英字で始め、英数字・_・- で 32 文字まで。後から変えられません。"
            placeholder={target === "class" ? "maintenance" : "area"}
            {disabled}
          /></label
        >
      {/if}
      <label
        >名前<input
          name="name"
          aria-label={`追加する${label}の名前`}
          required
          maxlength="64"
          {disabled}
        /></label
      >
      <button type="submit" {disabled}>{label}を追加</button>
    </form>
  {/key}
{/snippet}

{#snippet rowActions(target: AlarmLabelTarget, id: string, retired: boolean)}
  {#if retired}
    <button
      type="button"
      {disabled}
      onclick={() => edit({ op: "restore", target, key: id })}>戻す</button
    >
    <button
      type="button"
      {disabled}
      onclick={() => ask({ op: "delete", target, key: id })}>完全に消す…</button
    >
  {:else}
    <button
      type="button"
      {disabled}
      onclick={() => ask({ op: "retire", target, key: id })}>使わない…</button
    >
  {/if}
{/snippet}

<details
  class="labels"
  bind:open
  data-alarm-labels
  oninvalidcapture={() => (open = true)}
>
  <summary>種別・表・区分</summary>
  {#if question}
    <div class="confirm" role="group" aria-label="種別・区分の確認" use:shown>
      <p role="alert">{question.text}</p>
      {#if changed}
        <p role="status">
          内容が変わりました。確かめて、もう一度押してください。
        </p>
      {/if}
      <button type="button" {disabled} onclick={answer}
        >{question.button}</button
      >
      <button type="button" onclick={() => (asked = null)}>やめる</button>
    </div>
  {/if}

  <section aria-label="警報の種別">
    <h4>種別</h4>
    <p class="hint">
      重故障・保守・工程など、警報の扱いを分けるものです。重要度と ACK
      は、警報で種別を選んだときに入る初めの値で、警報ごとに変えられます。起きたことを残すだけの種別は、ACK
      を「不要（無音）」にします。「帯と件数」の「出さない」は、ACK
      が「不要（無音）」の警報にだけ効きます。ほかの警報と評価不能は、いつも帯に出ます。
    </p>
    {#if classes.length}
      <div class="scroll">
        <table aria-label="警報の種別">
          <thead
            ><tr
              ><th scope="col">キー</th><th scope="col">名前と訳</th><th
                scope="col">重要度</th
              ><th scope="col">ACK</th><th scope="col">帯と件数</th><th
                scope="col">操作</th
              ></tr
            ></thead
          >
          <tbody>
            {#each classes as row (row.key)}
              {@const pending = classDefaultsPending(definitions, row)}
              <tr data-alarm-class={row.key} class:retired={row.retired}>
                <th scope="row"
                  >{row.key}{#if row.retired}（使わない）{/if}</th
                >
                <td
                  >{@render nameForm(
                    "class",
                    row.key,
                    row,
                    classes,
                    "種別",
                  )}</td
                >
                <td
                  ><select
                    aria-label={`${row.name} の重要度`}
                    value={row.severity}
                    {disabled}
                    onchange={(event) =>
                      choose(event, row.severity, (value) =>
                        patchClass(row.key, {
                          severity: value as AlarmClass["severity"],
                        }),
                      )}
                    >{#each ALARM_SEVERITIES as [value, text] (value)}<option
                        {value}>{text}</option
                      >{/each}</select
                  ></td
                >
                <td
                  ><select
                    aria-label={`${row.name} の ACK`}
                    value={row.ackMode}
                    {disabled}
                    onchange={(event) =>
                      choose(event, row.ackMode, (value) =>
                        patchClass(row.key, {
                          ackMode: value as AlarmClass["ackMode"],
                        }),
                      )}
                    >{#each ALARM_CLASS_ACK_MODES as [value, text] (value)}<option
                        {value}>{text}</option
                      >{/each}</select
                  ></td
                >
                <td
                  ><label
                    ><input
                      type="checkbox"
                      aria-label={`${row.name} を帯と件数に出さない`}
                      checked={row.banner === false}
                      {disabled}
                      onchange={(event) => {
                        const hide = event.currentTarget.checked;
                        event.currentTarget.checked = !hide;
                        patchClass(row.key, { banner: !hide });
                      }}
                    /> 出さない</label
                  ></td
                >
                <td class="row-actions">
                  {#if pending}
                    <button
                      type="button"
                      {disabled}
                      onclick={() =>
                        ask({
                          op: "apply-class",
                          target: "class",
                          key: row.key,
                        })}>この種別の {pending} 件にも当てる…</button
                    >
                  {/if}
                  {@render rowActions("class", row.key, !!row.retired)}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {@render addForm("class", "種別", classes.length)}
  </section>

  <section aria-label="警報の区分">
    <h4>区分</h4>
    <p class="hint">
      エリア・工程など、警報を絞り込むための項目です。値は警報ごとに入れます。値の訳は持たず、どの言語でも入れた文字のまま出ます。
    </p>
    {#if labelKeys.length}
      <div class="scroll">
        <table aria-label="警報の区分">
          <thead
            ><tr
              ><th scope="col">キー</th><th scope="col">名前と訳</th><th
                scope="col">操作</th
              ></tr
            ></thead
          >
          <tbody>
            {#each labelKeys as row (row.key)}
              <tr data-alarm-label-key={row.key} class:retired={row.retired}>
                <th scope="row"
                  >{row.key}{#if row.retired}（使わない）{/if}</th
                >
                <td
                  >{@render nameForm(
                    "labelKey",
                    row.key,
                    row,
                    labelKeys,
                    "区分",
                  )}</td
                >
                <td class="row-actions"
                  >{@render rowActions("labelKey", row.key, !!row.retired)}</td
                >
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {@render addForm("labelKey", "区分", labelKeys.length)}
  </section>

  <section aria-label="警報の表">
    <h4>表</h4>
    <p class="hint">
      アラーム一覧に、種別ごとのタブとして出す表です。種別の無い警報と、どの表にも載せていない種別は、最初の表に出ます。表を作っても、すべての警報を出す「現在」と「履歴」は残ります。画面に置く「今出ている警報」と「警報の履歴」の一覧でも、出す表に選べます。
    </p>
    {#if tables.length}
      <div class="scroll">
        <table aria-label="警報の表">
          <thead
            ><tr
              ><th scope="col">名前と訳</th><th scope="col">見せ方</th><th
                scope="col">載せる種別</th
              ><th scope="col">操作</th></tr
            ></thead
          >
          <tbody>
            {#each tables as row (row.id)}
              <tr data-alarm-table={row.id}>
                <td>{@render nameForm("table", row.id, row, tables, "表")}</td>
                <td
                  ><select
                    aria-label={`${row.name} の見せ方`}
                    value={row.view}
                    {disabled}
                    onchange={(event) =>
                      choose(event, row.view, (value) =>
                        patchTable(row.id, () => ({
                          view: value as AlarmTable["view"],
                        })),
                      )}
                    ><option value="current">今出ているもの</option><option
                      value="events">起きた順</option
                    ></select
                  ></td
                >
                <td>
                  <div class="checks">
                    {#each activeClasses as item (item.key)}
                      <label
                        ><input
                          type="checkbox"
                          aria-label={`${row.name} に ${item.name} を載せる`}
                          checked={row.classes.includes(item.key)}
                          {disabled}
                          onchange={(event) => carry(event, row.id, item.key)}
                        />{item.name}</label
                      >
                    {/each}
                    {#if !row.classes.length}<span class="hint"
                        >種別を載せていません。</span
                      >{/if}
                  </div>
                </td>
                <td
                  ><button
                    type="button"
                    {disabled}
                    onclick={() => edit({ op: "remove-table", id: row.id })}
                    >表を削除</button
                  ></td
                >
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {@render addForm("table", "表", tables.length)}
  </section>
</details>

<style>
  .labels {
    min-width: 0;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    padding: 6px 8px;
  }
  summary {
    cursor: pointer;
  }
  section {
    display: grid;
    gap: 6px;
    margin-top: 10px;
    min-width: 0;
  }
  h4,
  .hint {
    margin: 0;
  }
  h4 {
    font-size: 13px;
  }
  .hint {
    color: var(--banto-text-muted);
    font-size: 12px;
  }
  .scroll {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
  }
  th,
  td {
    padding: 4px 6px;
    text-align: left;
    border-bottom: 1px solid var(--banto-border);
  }
  tr.retired th {
    color: var(--banto-text-muted);
  }
  td input:not([type="checkbox"]) {
    min-width: 8em;
    width: 100%;
    box-sizing: border-box;
  }
  .names {
    display: grid;
    gap: 4px;
  }
  .add,
  .row-actions,
  .checks {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .add {
    font-size: 12px;
  }
  .add label,
  .checks label {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .labels button {
    white-space: nowrap;
  }
  td.row-actions {
    display: table-cell;
  }
  .confirm {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
    padding: 6px 10px;
    border: 1px solid var(--banto-primary);
    border-radius: 6px;
    font-size: 12px;
  }
  .confirm p {
    flex-basis: 100%;
    margin: 0;
  }
</style>
