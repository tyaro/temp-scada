<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import type { Project } from "../project";
  import { resolveEquipmentSlot, type EquipmentContext } from "../symbol-slots";
  import type { EquipmentTagView } from "../tagout";
  import { withTagBlock } from "../tagout-marks";
  import {
    buildOperationRequest,
    checkOperationInput,
    confirmationBinding,
    confirmationContent,
    confirmationStale,
    STALE_CONFIRMATION_TEXT,
    inputDecimals,
    operationRows,
    reasonText,
    selectedButtonIndex,
    stepOperationInput,
    type OperationChoice,
  } from "../operation";
  import {
    faceplateNotice,
    ipcErrorText,
    OPERATION_VIEW_REFRESH_MS,
    rowConditionText,
    rowStatus,
    writeErrorText,
    type OperationHost,
    type OperationPlacement,
    type RowAnswer,
    type ViewState,
  } from "../operation-faceplate";
  import {
    pressEnterAction,
    pressInputText,
    type PressStage,
  } from "../press-write";

  /**
   * 画面の要素を押して開く入力の小窓（screen-write-entry §5.1・§5.2、#312 W1b）。
   * 入力の検査・書ける条件・権限・確認の中身・要求・結果の文は機器の小窓の
   * 操作の行と同じ関数を使い、送るのは確認に出した値だけ。
   * 切替スイッチのボタン（`buttonIndex`、#312 W2b）は選択を出さず、照会が
   * 返って押せればそのボタンの確認の段から始める（押せなければ理由だけ）。
   */
  let {
    equipmentId,
    slotName,
    buttonIndex,
    project,
    equipmentContext,
    host,
    placement,
    tag = null,
    onclose,
    onresult,
    onsending,
  }: {
    equipmentId: string;
    slotName: string;
    /** 切替スイッチで押したボタン（§5.2）。無ければボタンの選択を出す。 */
    buttonIndex?: number;
    project: Project;
    equipmentContext: EquipmentContext;
    host: OperationHost;
    placement: OperationPlacement;
    /**
     * 機器の札の見え方（equipment-tagout §7、#315 T4b）。札・確かめられないときは
     * 押せない理由を出す。無ければ札で止めない。
     */
    tag?: EquipmentTagView | null;
    onclose: () => void;
    /** 送った結果。`ok` は null、それ以外は要素の横に出す理由の文。 */
    onresult: (text: string | null) => void;
    /** 送信中になった・終わった（#470 レビュー。押し直しで作り直さない判定に使う）。 */
    onsending?: (busy: boolean) => void;
  } = $props();

  const equipment = $derived(
    project.equipment?.find((item) => item.id === equipmentId),
  );
  const row = $derived(
    operationRows(project, equipmentId).find(
      (item) => item.slotName === slotName,
    ),
  );
  const slot = $derived(
    project.equipmentTypes
      ?.find((type) => type.id === equipment?.typeId)
      ?.slots.find((item) => item.name === slotName),
  );
  const display = $derived(
    row
      ? resolveEquipmentSlot(
          equipmentId,
          row.slotName,
          row.slotType,
          equipmentContext,
        )
      : null,
  );
  const decimals = $derived(
    inputDecimals(
      project,
      placement.screenId,
      placement.objectId,
      slotName,
      placement.cell,
    ),
  );

  let viewState = $state<ViewState>({ status: "loading" });
  let stage = $state<PressStage>({ stage: "input" });
  let text = $state(
    untrack(() =>
      display
        ? pressInputText(
            display,
            decimals ?? row?.input?.step?.decimals ?? null,
          )
        : "",
    ),
  );
  let inputError = $state<string>();
  let answer = $state<RowAnswer | null>(null);
  let executeEl = $state<HTMLButtonElement>();
  let cancelEl = $state<HTMLButtonElement>();
  let closeTimer: ReturnType<typeof setTimeout> | undefined;
  let rootEl = $state<HTMLElement>();
  let alive = true;
  onDestroy(() => {
    alive = false;
    clearTimeout(closeTimer);
  });

  let issued = 0,
    reading = 0;
  async function refresh() {
    const ticket = ++issued;
    reading++;
    try {
      const view = await host.view(equipmentId);
      if (ticket === issued) {
        const first = viewState.status === "loading";
        viewState = { status: "ready", view };
        if (first) void focusInitialWhenReady();
      }
    } catch (error) {
      if (ticket === issued)
        viewState = { status: "error", message: ipcErrorText(error) };
    } finally {
      reading--;
    }
  }
  /**
   * 初めの照会が返って入力欄・ボタンが押せるようになったら、そこへ焦点を移す。
   * 開いた直後は照会中で押せないので、小窓の管理は見出しへ焦点を置いている。
   * 焦点がまだ見出し（か小窓の外の body）にあるときだけ移し、利用者が
   * 動かした焦点は奪わない。押せないままなら見出しに残す。
   */
  async function focusInitialWhenReady() {
    await tick();
    if (!alive || !rootEl || !focusOnHeading()) return;
    const initial = rootEl.querySelector<HTMLElement>(
      "[data-press-write-initial]",
    );
    if (!initial) return;
    initial.focus({ preventScroll: true });
    if (initial instanceof HTMLInputElement) initial.select();
  }
  /** 焦点がまだ見出し（か小窓の外の body）にあるか。利用者が動かした焦点は奪わない。 */
  function focusOnHeading(): boolean {
    const popup = rootEl?.closest<HTMLElement>("[data-preview-popup]");
    const active = document.activeElement;
    return (
      active === document.body ||
      (active instanceof HTMLElement &&
        !!popup?.contains(active) &&
        active.hasAttribute("data-popup-move"))
    );
  }
  // 照会は開いたときと、開いている間は機器の小窓と同じ間隔だけ（§5.4）。
  $effect(() => {
    void untrack(() => refresh());
    const timer = setInterval(() => {
      if (!reading) void refresh();
    }, OPERATION_VIEW_REFRESH_MS);
    return () => clearInterval(timer);
  });

  const sending = $derived(stage.stage === "sending");
  const notice = $derived(faceplateNotice(viewState, placement, false, host));
  /** 押せない理由（札・権限・書込み停止・書ける条件・slot が書けない）。null は押せる。 */
  const blocked = $derived(withTagBlock(tag, baseBlocked()));
  function baseBlocked(): string | null {
    if (!row || !equipment) return "この slot は書けません";
    const slotView =
      viewState.status === "ready"
        ? viewState.view.slots.find((item) => item.slot === slotName)
        : undefined;
    if (notice.disabled) return notice.disabled;
    return rowConditionText(
      row,
      row.when
        ? resolveEquipmentSlot(
            equipmentId,
            row.when.slotName,
            row.when.slotType,
            equipmentContext,
          )
        : null,
      slotView?.blocked,
      slotView?.taggedOut,
    );
  }
  const disabled = $derived(blocked !== null || sending);
  const status = $derived(row ? rowStatus(null, answer, row) : null);
  const resultText = $derived(
    status
      ? (status.notice
          ? [status.notice.text]
          : [...status.texts, ...(status.reason ? [status.reason] : [])]
        ).join(" · ")
      : "",
  );
  const unit = $derived(slot?.scale?.unit);
  const heading = $derived(row?.label || slot?.label || slotName);
  const selected = $derived(
    row && display ? selectedButtonIndex(row, display) : null,
  );
  const goodNumber = $derived(
    display?.state === "good" && display.value.type === "number"
      ? display.value.value
      : null,
  );

  /**
   * 成功の後の「1 秒後に閉じる」をやめる。成功の表示の間に入力を変えたり
   * 次の操作を始めたら、小窓を閉じない（次の結果を隠さない）。
   */
  function keepOpen() {
    clearTimeout(closeTimer);
    closeTimer = undefined;
  }

  /**
   * 切替スイッチのボタン（W2b）: 初めの照会が返って押せるようになったら、
   * 1 度だけそのボタンの確認の段へ進める。押せないままなら理由だけを出す。
   */
  let asked = false;
  /** 確認の間に Hub が変わって閉じた確認（送っていない）。確かめ直しの道を出す。 */
  let stale = $state<{ choice: OperationChoice } | null>(null);
  $effect(() => {
    if (buttonIndex === undefined || asked) return;
    if (viewState.status !== "ready" || blocked !== null || !display) return;
    asked = true;
    const index = buttonIndex;
    untrack(() => void ask({ buttonIndex: index }, false));
  });

  /**
   * 確認の段へ進める（入力は検査を通ったときだけ）。`byUser` が偽（切替
   * スイッチの自動の確認）なら、焦点は見出しにあるときだけ移す。
   */
  async function ask(choice: OperationChoice, byUser = true) {
    keepOpen();
    if (!row || !equipment || !display || disabled) return;
    let expectedValue: boolean | number;
    if ("buttonIndex" in choice) {
      const button = row.buttons[choice.buttonIndex];
      if (!button) return;
      expectedValue = button.value;
    } else {
      const parsed = checkOperationInput(project, placement, row, choice.input);
      if (!parsed.ok) {
        inputError = reasonText(parsed.reason);
        return;
      }
      expectedValue = parsed.value;
    }
    // 確認は開いたときの読取りの Hub に結び付ける。保留なら開かない（§7.1 の 7）。
    const hub = confirmationBinding(host);
    if (hub === null) return;
    inputError = undefined;
    stale = null;
    stage = {
      stage: "confirm",
      choice,
      expectedValue,
      content: confirmationContent(equipment, row, display, choice),
      shownAt: performance.now(),
      hub,
    };
    await tick();
    if (!byUser && (!alive || !focusOnHeading())) return;
    // 数値は「実行」、ボタンの選択は「取消」が既定（段階3 §8）。
    ("input" in choice ? executeEl : cancelEl)?.focus();
  }

  /** 確認の間に Hub が変わった: 確認を閉じ、送らずに理由を出す（新しい値で確認し直す）。 */
  function closeStale(target: Extract<PressStage, { stage: "confirm" }>) {
    stage = { stage: "input" };
    stale = { choice: target.choice };
    answer = {
      kind: "error",
      message: STALE_CONFIRMATION_TEXT,
      value: target.expectedValue,
    };
  }
  $effect(() => {
    const target = stage;
    if (target.stage === "confirm" && confirmationStale(host, target.hub))
      untrack(() => closeStale(target));
  });

  async function send() {
    const target = stage;
    if (target.stage !== "confirm" || !row || disabled) return;
    if (confirmationStale(host, target.hub)) {
      closeStale(target);
      return;
    }
    keepOpen();
    stage = { stage: "sending" };
    onsending?.(true);
    let ok = false;
    try {
      const result = await host.write(
        buildOperationRequest({
          projectId: host.projectId,
          projectDigest: host.projectDigest,
          screenId: placement.screenId,
          objectId: placement.objectId,
          equipmentId,
          slotName,
          choice: target.choice,
          expectedValue: target.expectedValue,
          cell: placement.cell,
          hub: target.hub,
        }),
      );
      answer = { kind: "result", result, atMs: Date.now() };
      ok = result.outcome === "ok";
    } catch (error) {
      answer = {
        kind: "error",
        message: writeErrorText(error),
        value: target.expectedValue,
      };
    }
    stage = { stage: "done" };
    onsending?.(false);
    onresult(ok ? null : resultText);
    if (!alive) return;
    // 成功は 1 秒後に閉じる。それ以外は閉じない（見落とさない）。
    if (ok) closeTimer = setTimeout(() => alive && onclose(), 1000);
    await refresh();
  }

  function inputKey(event: KeyboardEvent) {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    if (pressEnterAction(stage, event) === "confirm") void ask({ input: text });
  }
  function changed() {
    keepOpen();
    stale = null;
    // 確認の後に入力を変えたら確認を消して入力へ戻る。
    if (stage.stage === "confirm" || stage.stage === "done")
      stage = { stage: "input" };
    inputError = undefined;
  }
  function stepInput(direction: 1 | -1) {
    const input = row?.input;
    if (disabled || !input?.step) return;
    const result = stepOperationInput(text, goodNumber, direction, {
      min: input.min,
      max: input.max,
      step: input.step,
    });
    if (!result.ok) {
      if (result.reason !== "no_value") inputError = reasonText(result.reason);
      return;
    }
    text = result.text;
    changed();
  }
  /** 「実行」のキー: 確認の表示の後に押し下げた Enter だけで送る。Space では送らない。 */
  function executeKey(event: KeyboardEvent) {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    if (event.key === "Enter" && pressEnterAction(stage, event) === "send")
      void send();
  }
</script>

<div class="press-write" data-press-write-entry={slotName} bind:this={rootEl}>
  <div class="head">
    <strong data-press-write-heading>{heading}</strong>
    {#if display}<span class="current" data-press-write-current
        ><!-- 取得不能の文字は品質を含む（「-- · 未接続」）。Good だけ品質を足す。 -->現在値
        {display.text}{#if display.state === "good"}
          · {display.label}{/if}</span
      >{/if}
  </div>
  {#if notice.banner}<p class="banner" role="status">{notice.banner}</p>{/if}
  {#if blocked}<p class="blocked" role="status" data-press-write-blocked>
      {blocked}
    </p>{/if}
  {#if row?.input}
    <div class="input-row">
      <input
        type="text"
        inputmode="decimal"
        aria-label={`${heading}（${row.input.min}〜${row.input.max}）`}
        data-press-write-initial={disabled ? undefined : ""}
        {disabled}
        bind:value={text}
        oninput={changed}
        onkeydown={inputKey}
        aria-invalid={inputError ? "true" : undefined}
      />{#if row.input.step}
        {@const noOrigin = !text && goodNumber === null}
        <button
          type="button"
          class="step"
          aria-label={`${heading}を増やす`}
          title={`${row.input.step.size} 増やす`}
          disabled={disabled || noOrigin}
          onclick={() => stepInput(1)}>▲</button
        ><button
          type="button"
          class="step"
          aria-label={`${heading}を減らす`}
          title={`${row.input.step.size} 減らす`}
          disabled={disabled || noOrigin}
          onclick={() => stepInput(-1)}>▼</button
        >
      {/if}
    </div>
    <p class="range" data-press-write-range>
      {row.input.min}〜{row.input.max}{#if unit}&nbsp;{unit}{/if}
    </p>
  {:else if row && buttonIndex !== undefined}
    {@const button = row.buttons[buttonIndex]}
    {#if button && stage.stage !== "confirm"}<p
        class="choice"
        data-press-write-choice
      >
        {button.label} を書く
      </p>{/if}
  {:else if row}
    <div class="choices" role="group" aria-label={heading}>
      {#each row.buttons as button (button.index)}
        <button
          type="button"
          class:selected={selected === button.index}
          aria-pressed={selected === button.index ? "true" : "false"}
          data-press-write-initial={disabled || button.index !== 0
            ? undefined
            : ""}
          {disabled}
          onclick={() => void ask({ buttonIndex: button.index })}
          >{button.label}</button
        >
      {/each}
    </div>
  {/if}
  {#if inputError}<p class="error" role="alert">{inputError}</p>{/if}
  {#if stale && stage.stage === "input"}
    <div class="error" role="alert" data-press-write-stale>
      <p>{STALE_CONFIRMATION_TEXT}</p>
      <button
        type="button"
        data-press-write-reconfirm
        onclick={() => stale && void ask(stale.choice)}>確かめ直す</button
      >
    </div>
  {/if}
  {#if stage.stage === "confirm"}
    <div class="confirm" data-press-write-confirm>
      {#if host.simulated}<p class="simulated-note" data-operation-simulated>
          模擬: Hub へは送らず、模擬値を変えます
        </p>{/if}
      <p data-operation-confirm-value>
        {stage.content.currentText} → {stage.content.writeText}
      </p>
    </div>
  {/if}
  {#if stage.stage === "sending"}<p class="sending" role="status">
      送信中（閉じても、送った書込みは取り消されません）
    </p>{/if}
  {#if stage.stage === "done" && resultText}
    <p
      class="result"
      class:failed={answer?.kind === "error" ||
        (answer?.kind === "result" && answer.result.outcome !== "ok")}
      role="status"
      data-press-write-result
    >
      {resultText}
    </p>
  {/if}
  <div class="actions">
    <!-- 送信を始めたら「閉じる」（閉じても送った書込みは取り消さない）。 -->
    <button
      type="button"
      bind:this={cancelEl}
      data-press-write-initial={buttonIndex !== undefined &&
      stage.stage === "confirm"
        ? ""
        : undefined}
      onclick={onclose}
      >{stage.stage === "sending" || stage.stage === "done"
        ? "閉じる"
        : "取消"}</button
    ><button
      type="button"
      class="execute"
      bind:this={executeEl}
      disabled={blocked !== null || stage.stage === "input"}
      aria-disabled={stage.stage === "confirm" ? undefined : "true"}
      onkeydown={executeKey}
      onkeyup={(event) => {
        if (event.key === " ") event.preventDefault();
      }}
      onclick={() => void send()}>実行</button
    >
  </div>
</div>

<style>
  .press-write {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 12px 0;
  }
  p {
    margin: 0;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
  }
  .current,
  .choice,
  .range,
  .blocked,
  .simulated-note,
  .sending {
    color: var(--banto-text-muted);
  }
  .range {
    font-size: 12px;
  }
  .banner {
    padding: 4px 8px;
    border-radius: 4px;
    background: var(--banto-warning-bg, var(--banto-surface));
  }
  .input-row {
    display: flex;
    gap: 4px;
  }
  .input-row input {
    flex: 1;
    min-width: 0;
    text-align: right;
    font: inherit;
  }
  .step {
    width: 2em;
  }
  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .choices button.selected {
    border-color: var(--banto-primary);
    background: var(--banto-primary-tint, var(--banto-surface));
  }
  .confirm {
    border-top: 1px solid var(--banto-border);
    padding-top: 6px;
  }
  .confirm [data-operation-confirm-value] {
    font-weight: bold;
  }
  .error,
  .result.failed {
    color: var(--banto-danger);
  }
  /* 送信中・結果の表示中も焦点を残すため disabled にしない（押しても送らない）。 */
  .execute[aria-disabled="true"] {
    opacity: 0.6;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
</style>
