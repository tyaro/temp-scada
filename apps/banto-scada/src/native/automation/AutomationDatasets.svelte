<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { createReader } from "./automations";
  import type { DatasetExporter } from "./dataset-export.svelte";
  import {
    DATASET_ANSWER_MS,
    TIME_EXAMPLE,
    buildQuery,
    cellText,
    datasetIssue,
    emptyInput,
    filterChoices,
    isOtherHub,
    newFilter,
    opTakesValue,
    opText,
    sortText,
    type ConditionInput,
    type DatasetCursor,
    type DatasetHost,
    type DatasetIssue,
    type DatasetList,
    type DatasetPage,
    type DatasetQuery,
    type Datasets,
    type QueryInput,
  } from "./datasets";

  /**
   * DB に記録したものの一覧（S10b B5b）: Hub の Dataset を選び、条件を付けて 1 ページ
   * ずつ見る。CSV は、出している一覧と同じ条件で書く。Hub に聞くのは押したときだけ。
   */
  let {
    host,
    hubId,
    databaseKey,
    allowed,
    exporter,
  }: {
    host: DatasetHost;
    /** server が今つながっている Hub。 */
    hubId?: string;
    /** 今の鍵の登録の印。無ければ、鍵が無い。 */
    databaseKey?: string;
    /** CSV を書き出してよい人か。決めるのは host。 */
    allowed: boolean;
    exporter: DatasetExporter;
  } = $props();

  let names = $state.raw<Datasets | null>(null);
  let chosen = $state("");
  let list = $state.raw<DatasetList | null>(null);
  let input = $state<QueryInput>({ args: {}, filters: [], sort: 0 });
  /** 出しているページと、それを読んだ条件。`from` は、先頭のページから数えた件数。 */
  let shown = $state.raw<{
    query: DatasetQuery;
    page: DatasetPage;
    from: number;
  } | null>(null);
  let issue = $state.raw<DatasetIssue | null>(null);
  let reading = $state(false);

  type Asked =
    | { of: "names"; answer: Datasets }
    | { of: "list"; answer: DatasetList }
    | { of: "page"; answer: DatasetPage; query: DatasetQuery; from: number };
  let read: () => Promise<Asked>;
  // 1 度に 1 つ。次を頼むと、前の答えは後から届いても採らない。
  const reader = createReader<Asked>(
    () => read(),
    (got) => {
      reading = false;
      if ("error" in got) return refuse(datasetIssue(got.error));
      const asked = got.value;
      if (asked.of === "page") {
        const { query, answer: page, from } = asked;
        shown = { query, page, from };
        return;
      }
      if (asked.of === "names") {
        // 待つ間に見た状態のほうが新しければ、前の鍵の答え。
        const kind = changes === askedAt ? null : outdated(asked.answer);
        if (kind) refuse(datasetIssue({ kind }));
        else names = asked.answer;
      } else if (asked.answer.key !== names?.key)
        refuse(datasetIssue({ kind: "keyChanged" }));
      else {
        input = emptyInput(asked.answer);
        list = asked.answer;
      }
    },
    DATASET_ANSWER_MS,
  );
  onDestroy(() => reader.cancel());
  function ask(next: () => Promise<Asked>) {
    issue = null;
    reading = true;
    askedAt = changes;
    read = next;
    reader.ask();
  }

  function forget(what: "list" | "names") {
    shown = null;
    list = null;
    chosen = "";
    if (what === "names") names = null;
  }
  function refuse(why: DatasetIssue) {
    if (why.then === "list" || why.then === "names") forget(why.then);
    issue = why;
  }
  // Hub か鍵が替わったら、前のものを残さない。状態は数秒ごとに読むので、読んだばかりの
  // 一覧のほうが新しいことがある: 見比べるのは、状態の値が変わったときだけ。
  const connected = $derived(hubId);
  const registered = $derived(databaseKey);
  /** 状態の Hub か鍵が替わった回数と、最後に頼んだときの回数。 */
  let changes = 0;
  let askedAt = 0;
  /** 今の状態の Hub と鍵で読んだものでなければ、その理由。 */
  function outdated(of: Datasets): string | null {
    if (isOtherHub(of.hubId, connected)) return "otherHub";
    if (registered === undefined) return "noKey";
    return registered === of.key ? null : "keyChanged";
  }
  $effect(() => {
    void connected;
    void registered;
    untrack(() => {
      changes += 1;
      const kind = names && outdated(names);
      if (!kind) return;
      reader.cancel();
      reading = false;
      refuse(datasetIssue({ kind }));
    });
  });
  async function save(query: DatasetQuery) {
    const why = await exporter.start(query);
    // 待っている間に、別の一覧を出していることがある。
    if (why && why.then !== "again" && shown?.query === query) refuse(why);
  }

  function askNames() {
    forget("names");
    ask(async () => ({ of: "names", answer: await host.names() }));
  }
  function choose() {
    const name = chosen;
    forget("list");
    chosen = name;
    if (name) ask(async () => ({ of: "list", answer: await host.list(name) }));
    else {
      reader.cancel();
      reading = false;
      issue = null;
    }
  }
  function askPage(
    query: DatasetQuery,
    cursor: DatasetCursor | null,
    from: number,
  ) {
    ask(async () => ({
      of: "page",
      answer: await host.page(query, cursor),
      query,
      from,
    }));
  }
  /** 入れてある条件で、先頭から。 */
  function show(pageSize?: number) {
    if (!list) return;
    const built = buildQuery(list, input);
    if ("missing" in built) {
      issue = {
        text:
          built.type === "timestamp"
            ? `「${built.missing}」に、日付か時刻を ${TIME_EXAMPLE} の形で入れてください。`
            : `「${built.missing}」の値を入れてください。`,
      };
      return;
    }
    askPage(built.query, pageSize ? { token: null, pageSize } : null, 0);
  }

  const choices = $derived(list ? filterChoices(list) : []);
  const choiceOf = (column: string) =>
    choices.find((choice) => choice.field.name === column);
  /** 条件を変えたのに、まだ表示し直していない。 */
  const edited = $derived.by(() => {
    if (!list || !shown) return false;
    const built = buildQuery(list, input);
    return (
      "missing" in built ||
      JSON.stringify(built.query) !== JSON.stringify(shown.query)
    );
  });
  const exporting = $derived(exporter.name !== null);
</script>

{#snippet valueInput(value: ConditionInput, type: string, label: string)}
  {#if type === "bool"}
    <select bind:value={value.text} aria-label={label} disabled={value.isNull}>
      <option value="true">true</option>
      <option value="false">false</option>
    </select>
  {:else if type === "timestamp"}
    <!-- 日時の欄（datetime-local）は 1 ミリ秒までなので、表の値をそのまま写せない。 -->
    <input
      type="text"
      class="time"
      placeholder={TIME_EXAMPLE}
      bind:value={value.text}
      aria-label={label}
      disabled={value.isNull}
    />
  {:else}
    <input
      type="text"
      inputmode={type === "string" ? "text" : "decimal"}
      bind:value={value.text}
      aria-label={label}
      disabled={value.isNull}
    />
  {/if}
{/snippet}

<section aria-label="DB の記録" data-automation-datasets>
  <h3>DB の記録</h3>
  <div class="line">
    <button
      type="button"
      disabled={reading}
      onclick={askNames}
      data-dataset-names>{names ? "一覧を読み直す" : "DB の記録を見る"}</button
    >
    {#if names?.names.length}
      <label
        >見る一覧
        <select
          bind:value={chosen}
          onchange={choose}
          disabled={reading}
          data-dataset-name
        >
          <option value="">選んでください</option>
          {#each names.names as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select></label
      >
    {/if}
    {#if reading}<span role="status">読んでいます…</span>{/if}
  </div>
  {#if names && !names.names.length}
    <p data-dataset-none>
      この鍵で読める一覧がありません。Hub の管理画面で Dataset を登録し、DB
      操作専用キーに schema と rows の権限を付けてください。
    </p>
  {/if}

  {#if exporter.name !== null}
    <div class="line" data-dataset-exporting>
      <span role="status"
        >{exporter.cancelling
          ? "やめるよう頼みました。結果を待っています…"
          : `「${exporter.name}」を CSV に書き出しています…`}</span
      >
      <span>{exporter.rows} 件</span>
      <button
        type="button"
        disabled={exporter.cancelling}
        onclick={() => void exporter.cancel()}
        data-dataset-export-cancel>書き出しをやめる</button
      >
    </div>
  {:else if exporter.result}
    <p
      class:notice={exporter.result.failed}
      role={exporter.result.failed ? "alert" : "status"}
      data-dataset-export-result
    >
      {exporter.result.text}
    </p>
  {/if}

  {#if issue}
    {@const { then, pageSize } = issue}
    <div class="notice line" role="alert" data-dataset-issue>
      <span>{issue.text}</span>
      {#if then === "again"}
        <button type="button" onclick={() => show(pageSize)} data-dataset-again
          >{pageSize
            ? `${pageSize} 件ずつ読み直す`
            : "先頭から読み直す"}</button
        >
      {/if}
    </div>
  {/if}

  {#if list}
    {@const current = list}
    <form
      onsubmit={(event) => {
        event.preventDefault();
        show();
      }}
      data-dataset-form
    >
      {#each current.args as arg (arg.name)}
        <div class="line">
          <span>{arg.name}</span>
          {@render valueInput(input.args[arg.name], arg.type, arg.name)}
          {#if arg.nullable}
            <label
              ><input
                type="checkbox"
                bind:checked={input.args[arg.name].isNull}
              /> NULL</label
            >
          {/if}
        </div>
      {/each}
      {#each input.filters as filter, index (filter)}
        {@const choice = choiceOf(filter.column)}
        <div class="line" data-dataset-filter>
          <select
            value={filter.column}
            onchange={(event) => {
              const next = choiceOf(event.currentTarget.value);
              if (next) input.filters[index] = newFilter(next);
            }}
            aria-label="条件の列"
          >
            {#each choices as { field } (field.name)}
              <option value={field.name}>{field.name}</option>
            {/each}
          </select>
          {#if choice && opTakesValue(filter.op)}
            {@render valueInput(filter, choice.field.type, "条件の値")}
          {/if}
          <select bind:value={filter.op} aria-label="条件の比べ方">
            {#each choice?.ops ?? [] as op (op)}
              <option value={op}>{opText(op)}</option>
            {/each}
          </select>
          <button type="button" onclick={() => input.filters.splice(index, 1)}
            >条件を消す</button
          >
        </div>
      {/each}
      <div class="line">
        {#if choices.length}
          <button
            type="button"
            onclick={() => input.filters.push(newFilter(choices[0]))}
            data-dataset-filter-add>条件を足す</button
          >
        {/if}
        <label
          >並べ方
          <select bind:value={input.sort} data-dataset-sort>
            {#each current.page.sorts as sort, index (index)}
              <option value={index}>{sortText(sort)}</option>
            {/each}
          </select></label
        >
        <button
          type="submit"
          class="primary"
          disabled={reading}
          data-dataset-show>表示する</button
        >
      </div>
    </form>

    {#if shown}
      {@const { query, page, from } = shown}
      <div class="line">
        <span data-dataset-range
          >{page.rows.length
            ? `${from + 1}〜${from + page.rows.length} 件目${page.next ? "（続きがあります）" : "（ここまで）"}`
            : from
              ? "この先に記録はありません。"
              : "条件に合う記録はありません。"}</span
        >
        <button
          type="button"
          disabled={reading || edited || !from}
          onclick={() => askPage(query, null, 0)}
          data-dataset-first>先頭へ</button
        >
        <button
          type="button"
          disabled={reading || edited || !page.next}
          onclick={() => askPage(query, page.next, from + page.rows.length)}
          data-dataset-next>次へ</button
        >
        <button
          type="button"
          disabled={!allowed || exporting || edited}
          onclick={() => void save(query)}
          data-dataset-export>全部を CSV に保存</button
        >
      </div>
      {#if edited}
        <p class="detail" data-dataset-edited>
          条件を変えました。「表示する」を押すと、一覧と CSV に使います。
        </p>
      {:else if !allowed}
        <p class="detail">
          CSV
          に保存できるのは管理者だけです。保存するには、管理者でログインしてください。
        </p>
      {/if}
      <p class="detail">
        読んでいる間に DB が変わると、行が抜けたり、2
        度出たりすることがあります。CSV も、同じ時点の内容とは限りません。
      </p>
      <!-- 横にも長いので、キーでも送れるようにする。 -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <div
        class="table-wrap"
        tabindex="0"
        role="region"
        aria-label="DB の記録の表"
      >
        <table aria-label={`DB の記録: ${query.name}`}>
          <thead>
            <tr>
              {#each current.columns as column (column.name)}
                <th scope="col">{column.name}</th>
              {/each}
            </tr>
          </thead>
          <tbody>
            {#each page.rows as row, index (index)}
              <tr>
                {#each row as value, at (at)}
                  {@const text =
                    value === null
                      ? null
                      : cellText(current.columns[at].type, value)}
                  <!-- 長い値は欄では省くので、重ねると全部を見せる。 -->
                  <td title={text}
                    >{#if text === null}<span class="null">NULL</span
                      >{:else}{text}{/if}</td
                  >
                {/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
</section>

<style>
  section,
  form {
    display: grid;
    gap: 0.5rem;
    min-width: 0;
  }
  h3,
  p {
    margin: 0;
  }
  h3 {
    font-size: 0.95rem;
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem 0.8rem;
  }
  .detail,
  .null {
    color: var(--banto-text-muted);
  }
  .null {
    font-style: italic;
  }
  .notice {
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-danger);
    background: var(--banto-surface);
  }
  button,
  select,
  input:not([type="checkbox"]) {
    padding: 0.2rem 0.6rem;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  .time {
    width: 15rem;
  }
  button {
    white-space: nowrap;
  }
  button.primary {
    border-color: currentColor;
    font-weight: 600;
  }
  button:disabled,
  select:disabled,
  input:disabled {
    opacity: 0.55;
  }
  .table-wrap {
    max-height: 40vh;
    overflow: auto;
  }
  table {
    border-collapse: collapse;
  }
  th,
  td {
    max-width: 24rem;
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.6rem;
    text-align: left;
    vertical-align: top;
    white-space: pre;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
</style>
