import { tick, untrack } from "svelte";
type Control = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
/** `data-immediate` の欄は、変えたときにその場で確定するので、未適用の入力に数えない。 */
function controls(form: HTMLFormElement): Control[] {
  return [...form.elements].filter(
    (element): element is Control =>
      !element.hasAttribute("data-immediate") &&
      (element instanceof HTMLTextAreaElement ||
        element instanceof HTMLSelectElement ||
        (element instanceof HTMLInputElement &&
          !["button", "submit", "reset", "file"].includes(element.type))),
  );
}
/** 入力の保護だけを担当する。Project の適用と検証は既存 submit/command 経路へ戻す。 */
export function createDraftGuard(
  onError: (message: string) => void,
  validate: (forms: HTMLFormElement[]) => boolean,
  /** 未保存のフォームを見えるようにする（Promise なら、欄が見えるまで待つ）。 */
  reveal: (form: HTMLFormElement) => void | Promise<unknown> = () => {},
  beforeAllow: () => boolean = () => true,
) {
  // DOM の登録・解除は Svelte の teardown 内でも発生する。
  // レジストリの実体は通常の Set に置き、古い reactive snapshot から入力状態を復活させない。
  const dirty = new Set<HTMLFormElement>();
  let dirtyCount = $state(0);
  // 未適用のフォームの入れ替わり（件数は同じ）も表示へ届けるための版。
  let dirtyRevision = $state(0);
  let pending = $state<(() => void) | null>(null);
  // The confirmation dialog only for drafts that need an explicit apply (tags).
  // Other drafts are applied when the user leaves them (UX P1-2「離れたら確定」).
  let prompting = $state(false);
  let applying = false;
  const registry = new Map<
    HTMLFormElement,
    {
      reset: () => void;
      restore: () => void;
      accept: (control: Control) => void;
      explicit: () => boolean;
    }
  >();
  function track(form: HTMLFormElement, values?: Record<string, string>) {
    const saved = new Map<Control, { value: string; checked: boolean }>();
    const state = (element: Control) => ({
      value: element.value,
      checked: element instanceof HTMLInputElement ? element.checked : false,
    });
    const changed = (element: Control) => {
      const before = saved.get(element);
      const now = state(element);
      return (
        !before || now.value !== before.value || now.checked !== before.checked
      );
    };
    function change() {
      if (controls(form).some(changed)) dirty.add(form);
      else dirty.delete(form);
      dirtyCount = dirty.size;
      // 作用（action の update）の中から呼ばれても依存にしない。
      untrack(() => dirtyRevision++);
    }
    function reset() {
      saved.clear();
      for (const element of controls(form)) saved.set(element, state(element));
      change();
    }
    function restore() {
      for (const [element, before] of saved) {
        element.value = before.value;
        element.setCustomValidity("");
        element.removeAttribute("aria-invalid");
        if (element instanceof HTMLInputElement)
          element.checked = before.checked;
      }
      reset();
      form.dispatchEvent(new Event("reset", { bubbles: true }));
    }
    // A controlled form receives committed model values, without replacing dirty strings.
    function update(next?: Record<string, string>) {
      if (!next) return;
      const current = controls(form);
      for (const element of current) {
        const before = saved.get(element);
        const keep = before && changed(element);
        const value = next[element.name];
        if (value === undefined) continue;
        if (!keep) {
          element.value = value;
          element.setCustomValidity("");
          element.removeAttribute("aria-invalid");
        }
        saved.set(element, { value, checked: state(element).checked });
      }
      for (const element of saved.keys())
        if (!current.includes(element)) saved.delete(element);
      change();
    }
    if (values) update(values);
    else reset();
    registry.set(form, {
      reset,
      restore,
      accept(control) {
        if (control.form !== form) return;
        saved.set(control, state(control));
        change();
      },
      // Tag references (designer policy) and forms that create something new
      // are applied explicitly, never on leave.
      explicit: () =>
        form.hasAttribute("data-explicit-apply") ||
        controls(form).some(
          (element) =>
            element.hasAttribute("data-explicit-apply") && changed(element),
        ),
    });
    form.addEventListener("input", change);
    form.addEventListener("change", change);
    return {
      update,
      destroy() {
        form.removeEventListener("input", change);
        form.removeEventListener("change", change);
        registry.delete(form);
        dirty.delete(form);
        dirtyCount = dirty.size;
      },
    };
  }
  function resolvePending() {
    if ([...dirty].some((form) => registry.get(form)?.explicit()))
      prompting = true;
    else void apply();
  }
  let resolving = false;
  function allow(action: () => void): boolean {
    if (applying) return true;
    if (pending || resolving) return false;
    resolving = true;
    try {
      if (!beforeAllow()) return false;
    } finally {
      resolving = false;
    }
    if (!dirty.size) return true;
    pending = action;
    resolvePending();
    return false;
  }
  function beforeSubmit(form: HTMLFormElement): boolean {
    if (applying) return true;
    if (pending) return false;
    if ([...dirty].some((item) => item !== form)) {
      // Submitting one form also leaves the others: apply all of them together.
      // A dirty clicked form is applied with the others; a clean one is
      // submitted again afterwards so the clicked action still happens.
      const clean = !dirty.has(form);
      pending = () => {
        if (clean && form.isConnected) form.requestSubmit();
      };
      // Leave this submit event first: the browser ignores requestSubmit() on
      // a form that is still firing its submit event (microtasks run inside it).
      setTimeout(resolvePending);
      return false;
    }
    return true;
  }
  async function apply() {
    const action = pending;
    if (!action) return;
    // `data-draft-order="last"` のフォームは、ほかの draft の確定の後に送る（入力の順に依らない）。
    // 図形の文字（#305）は、新しく作るときの既定の色を確定後の塗り・不透明度で選ぶため。
    const forms = [...dirty].sort(
      (a, b) =>
        Number(a.dataset.draftOrder === "last") -
        Number(b.dataset.draftOrder === "last"),
    );
    pending = null;
    prompting = false;
    await tick();
    const invalid = forms.find(
      (form) => form.isConnected && !form.checkValidity(),
    );
    if (invalid) {
      onError("入力に不正な値があります。修正してから操作してください。");
      await reveal(invalid);
      await tick();
      invalid.reportValidity();
      return;
    }
    if (!validate(forms)) return;
    applying = true;
    try {
      for (const form of forms) {
        if (!form.isConnected) continue;
        form.requestSubmit();
        if (dirty.has(form)) {
          await reveal(form);
          await tick();
          controls(form)[0]?.focus();
          return;
        }
      }
    } finally {
      applying = false;
    }
    await tick();
    action();
  }
  async function discard() {
    const action = pending;
    if (!action) return;
    for (const form of [...dirty]) registry.get(form)?.restore();
    pending = null;
    prompting = false;
    await tick();
    action();
  }
  return {
    track,
    allow,
    beforeSubmit,
    acceptField: (control: Control) => {
      if (control.form) registry.get(control.form)?.accept(control);
    },
    submitted: (form: HTMLFormElement) => registry.get(form)?.reset(),
    apply,
    discard,
    cancel: () => {
      pending = null;
      prompting = false;
    },
    get pending() {
      return pending !== null;
    },
    get prompting() {
      return prompting;
    },
    get count() {
      return dirtyCount;
    },
    get dirty() {
      return dirtyCount > 0;
    },
    /** このフォームに未適用の入力があるか（表示の強調用、リアクティブ）。 */
    isDirty(form: HTMLFormElement | undefined): boolean {
      void dirtyRevision;
      return form ? dirty.has(form) : false;
    },
  };
}
