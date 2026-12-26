import { readEvents, subscribeDisplay } from "./delivery.js";
const embed = location.pathname === "/browser/embed/v1";
const options = new URLSearchParams(location.search);
const embedOptions = embed
  ? {
      screenId: options.get("screen") || undefined,
      locale: options.get("locale") === "en" ? "en" : "ja",
      theme: options.get("theme") === "light" ? "light" : "dark",
      notify: (event) =>
        parent.postMessage(
          { protocol: "banto-scada/operator-v1", event },
          location.origin,
        ),
    }
  : undefined;
let retryOpening,
  opening = false,
  embedUser,
  embedCapabilities;
const find = (selector) => document.querySelector(selector);
const form = find("form"),
  pending = find("section"),
  confirmButton = find("#confirm"),
  reconnect = find("#open"),
  logout = find("#logout"),
  retry = find("#retry");
const login = find("#login"),
  overview = find("#overview");
let timer,
  number,
  operator,
  stylesheet,
  stopDelivery,
  requestGeneration = 0;
const diagram = find("#diagram"),
  view = find("#view");
function closeDiagram() {
  diagramGeneration++;
  clearTimeout(retryOpening);
  retryOpening = undefined;
  if (embed) latestDisplay = undefined;
  diagram.hidden = true;
  find("main").hidden = false;
  find("body > header").hidden = false;
  operator?.close();
  operator = undefined;
  find("#diagram-info").textContent = "";
  find("#diagram-notice").textContent = "";
}
function loadStyle() {
  return new Promise((resolve, reject) => {
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = "/browser/operator.css";
    link.onload = resolve;
    link.onerror = () => {
      stylesheet = undefined;
      link.remove();
      reject(new Error());
    };
    document.head.append(link);
  });
}
let operationDigest,
  terminalId,
  latestDisplay,
  diagramGeneration = 0;
function operate(binding, command, request) {
  return call("operation", { binding, command, request }).then((reply) => {
    if (!reply || binding !== activeBinding) throw new Error();
    return reply;
  });
}
// A refusal as its code, the way the desktop host gives it; no code is a
// server that did not answer.
async function operationHistory(binding, request) {
  let reply;
  try {
    reply = await call("operation", { binding, command: "history", request });
  } catch (error) {
    if (typeof error?.code === "string") throw error.code;
    // The Runtime answers this fixed question unless its record is unreadable.
    if (error?.status === 400) throw "record_failed";
    throw new Error();
  }
  if (!reply || binding !== activeBinding) throw "unauthorized";
  return reply;
}
// The server binds both calls to this login: another person's is refused.
function languageOwner(binding) {
  const language = async (action, fields) => {
    const reply = await call(action, { binding, ...fields });
    if (!reply) throw new Error();
    return reply.locale;
  };
  const personal = latestDisplay?.access?.username
    ? {
        load: () => language("language"),
        save: (locale) => language("setLanguage", { locale }),
      }
    : undefined;
  return { id: terminalId, personal };
}
// The language of the list, for one login: `use` once it is restored. Until
// then, and when that fails, the alarms show their originals.
let listLanguage;
async function restoreListLanguage(binding) {
  const own = (listLanguage = { binding });
  const notice = find("#language-notice");
  notice.textContent = "";
  try {
    const module = await import("/browser/operator.js");
    if (listLanguage !== own) return;
    await module.listLanguage.restore(languageOwner(binding), (message) => {
      if (listLanguage === own) notice.textContent = message;
    });
    own.use = module.listLanguage;
    if (listLanguage === own) renderAlarms();
  } catch {
    setTimeout(() => {
      if (listLanguage !== own) return;
      listLanguage = undefined;
      renderAlarms();
    }, 5000);
  }
}
async function openDiagram() {
  const generation = diagramGeneration;
  const binding = activeBinding;
  const access = operationDigest
    ? {
        digest: operationDigest,
        invoke: (command, args) => {
          if (command === "operation_history")
            return operationHistory(binding, args.request);
          if (command !== "operation_view" && command !== "operation_write")
            throw new Error();
          return operate(
            binding,
            command === "operation_view" ? "view" : "write",
            args.request,
          );
        },
      }
    : undefined;
  // The diagram restores the language itself; the list then follows it.
  const own = (listLanguage = {
    binding,
    use: listLanguage?.binding === binding ? listLanguage.use : undefined,
  });
  const [module, file] = await Promise.all([
    import("/browser/operator.js"),
    call("project"),
    (stylesheet ??= loadStyle()),
  ]);
  if (!file) throw new Error();
  if (generation !== diagramGeneration) return;
  // Reading the Project takes time: an opening that was overtaken (another
  // login, binding or Project) must not tell the host page anything. Once
  // accepted, the diagram may still report while it closes.
  let accepted = false;
  const embedding = embedOptions && {
    ...embedOptions,
    notify: (event) => {
      if (accepted || generation === diagramGeneration)
        embedOptions.notify(event);
    },
  };
  const opened = await module.open(
    find("#canvas"),
    file,
    (message) => {
      find("#diagram-notice").textContent = message;
    },
    access,
    embedding,
    languageOwner(binding),
    async (connection, conditions) => {
      try {
        const page = await call("alarmHistory", {
          binding,
          connection,
          ...conditions,
        });
        if (page) return page;
      } catch (error) {
        // A timeout has a numeric `code` of its own.
        throw new Error(
          typeof error?.code === "string" ? error.code : "unreachable",
        );
      }
      throw new Error("unauthorized");
    },
  );
  own.use = module.listLanguage;
  if (generation !== diagramGeneration) {
    opened.close();
    return;
  }
  accepted = true;
  operator = opened;
  renderDisplay(latestDisplay);
}
find("#back").onclick = () => {
  closeDiagram();
  // The language may have been changed in the diagram.
  renderAlarms();
  view.focus();
};
find("#picker").onclick = (event) => operator?.picker(event.currentTarget);
view.onclick = async () => {
  if (view.disabled) return;
  view.disabled = true;
  try {
    await openDiagram();
  } catch {
    listLanguage = undefined;
    await run("status");
  } finally {
    view.disabled = false;
  }
};
let activeBinding;
function resetHistory() {
  find("#result").textContent = "";
  find("#events").replaceChildren();
}
function renderHistory(events) {
  const list = find("#events");
  list.replaceChildren();
  if (!events.length) list.textContent = "ACK 履歴はありません。";
  for (const e of events) {
    const entry = document.createElement("p");
    entry.textContent = [
      new Date(e.time).toLocaleString("ja-JP"),
      e.alarm,
      e.actor,
      e.personalId,
      e.terminal,
    ]
      .filter(Boolean)
      .join(" ／ ");
    list.append(entry);
  }
}
async function alarmAction(action, fields) {
  listHeld = true;
  stopDelivery?.();
  clearTimeout(timer);
  for (const button of document.querySelectorAll("main button"))
    button.disabled = true;
  const result = find("#result");
  result.textContent = action === "ack" ? "ACK を送信中…" : "履歴を照会中…";
  try {
    if (action === "operations") {
      const [{ outcomeText }, history] = await Promise.all([
        import("/browser/operator.js"),
        operate(activeBinding, "history", {}),
      ]);
      const list = find("#events");
      list.replaceChildren();
      result.textContent = "機器操作履歴（最新30件まで）";
      if (!history.rows.length) list.textContent = "操作履歴はありません。";
      for (const row of history.rows) {
        const entry = document.createElement("p");
        entry.textContent = [
          new Date(row.requestedAtMs).toLocaleString("ja-JP"),
          row.user,
          row.equipmentCode ?? row.equipmentId,
          row.slot,
          row.input ?? JSON.stringify(row.value),
          row.outcome ? outcomeText(row.outcome) : "結果未確定",
        ].join(" ／ ");
        list.append(entry);
      }
    } else {
      const reply = await call(action, fields);
      if (!reply) throw new Error();
      if (action === "history") {
        renderHistory(reply.events);
        result.textContent = "ACK 履歴（最新30件まで）";
      } else {
        find("#events").replaceChildren();
        result.textContent =
          {
            accepted: "ACK を受け付けました。",
            already_acknowledged: "確認済みです。",
            other_occurrence: "発報が変わりました。",
            store_error: "履歴を保存できませんでした。",
          }[reply.result] ??
          "ACK の成立を確認できません。履歴を照会してください。";
      }
    }
  } catch {
    find("#events").replaceChildren();
    result.textContent =
      action === "ack"
        ? "ACK の成立を確認できません。履歴を照会してください。"
        : "履歴を取得できません。";
  }
  await run("refresh");
}
find("#operations").onclick = () => alarmAction("operations");
find("#history").onclick = () => alarmAction("history");
function monitor({
  access,
  binding,
  operationDigest: digest,
  overview: status,
}) {
  if (activeBinding !== binding || operationDigest !== digest) {
    closeDiagram();
    resetHistory();
  }
  operationDigest = digest;
  find("#operations").hidden = !digest;
  activeBinding = binding;
  overview.hidden = embed;
  const grants = [
    access.operate && "機器操作",
    access.ack && "警報 ACK",
  ].filter(Boolean);
  find("#permissions").textContent =
    (access.username ?? "ログインなし・全操作可") +
    " ／ " +
    (grants.length ? "権限　" + grants.join("・") : "ReadOnly（閲覧のみ）");
  find("#hub").textContent =
    status.hub === "connected" ? "Hub 接続中" : "Hub 接続を確認できません";
  find("#updated").textContent =
    "最終受信 " + new Date().toLocaleTimeString("ja-JP");
}
let alarmRowsKey;
// While an action or a read is under way its buttons are disabled: a language
// that is restored meanwhile must not draw the rows again with live ones. The
// answer of `run` draws them.
let listHeld = false;
function renderAlarms() {
  if (listHeld || overview.hidden || !latestDisplay) return;
  const { access, ackAvailable, binding, hasProject } = latestDisplay;
  const alarms = latestDisplay.overview.alarms;
  if (
    hasProject &&
    alarms?.languages?.length &&
    listLanguage?.binding !== binding
  )
    void restoreListLanguage(binding);
  const language =
    hasProject && listLanguage?.binding === binding
      ? listLanguage.use
      : undefined;
  const locale = language?.locale();
  const ackBinding = access.ack && ackAvailable ? binding : null;
  const key = JSON.stringify([alarms, ackBinding, locale]);
  if (key === alarmRowsKey) return;
  find("#history-original").hidden = !alarms?.languages?.includes(locale);
  renderAlarmRows(alarms, ackBinding, language);
  alarmRowsKey = key;
}
function renderAlarmRows(alarms, binding, language) {
  const rows = find("#rows");
  rows.replaceChildren();
  const states = {
    active_unacked: "未確認（発生中）",
    active_acked: "確認済み（発生中）",
    returned_unacked: "復帰・未確認",
    pending: "発報待ち",
    normal: "正常",
  };
  const severity = { high: "高", medium: "中", low: "低" };
  find("#alarms").textContent = !alarms
    ? "警報サーバーの現在情報を取得できません"
    : (alarms.engine === "running"
        ? "監視中"
        : "監視未確立・状態を確認してください") +
      " ／ 表示 " +
      alarms.rows.length +
      " 件" +
      (alarms.storageError ? " ／ 履歴の保存エラー" : "");
  for (const row of alarms?.rows ?? []) {
    const item = document.createElement("li");
    const shown = language?.text(row) ?? row;
    const text = (value, lang) => {
      const node = document.createElement("span");
      node.textContent = value;
      if (lang) node.lang = lang;
      return node;
    };
    const heading = document.createElement("strong");
    heading.append(
      text(shown.name, shown.nameLang),
      "　" +
        (states[row.state] ?? "不明") +
        (row.unavailable ? " ／ 評価不能" : ""),
    );
    const details = [
      shown.message && text(shown.message, shown.messageLang),
      row.severity && "重要度 " + (severity[row.severity] ?? "不明"),
      row.time != null && new Date(row.time).toLocaleString("ja-JP"),
    ].filter(Boolean);
    item.append(
      heading,
      ...details.flatMap((part, index) => (index ? [" ／ ", part] : [part])),
    );
    if (binding && row.target) {
      const ack = document.createElement("button");
      ack.textContent = "ACK";
      ack.setAttribute("aria-label", shown.name + " を ACK");
      ack.onclick = () => alarmAction("ack", { target: row.target, binding });
      item.append(ack);
    }
    rows.append(item);
  }
}
function show(text, element) {
  alarmRowsKey = undefined;
  login.hidden = overview.hidden = true;
  find("h1").textContent = "ブラウザ端末の登録";
  find("#message").textContent = text;
  if (element !== logout) {
    closeDiagram();
    resetHistory();
    login.reset();
  }
  for (const selector of [
    "#rows",
    "#permissions",
    "#hub",
    "#alarms",
    "#updated",
  ])
    find(selector).replaceChildren();
  for (const node of [form, pending, reconnect, logout, retry])
    node.hidden = node !== element;
}
async function call(action, fields = {}) {
  const response = await fetch("/api/v1/browser", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ action, ...fields }),
    redirect: "error",
    // Longer than the 8 s in which the server answers (operator.rs).
    signal: AbortSignal.timeout(
      action === "operation" && fields.command === "write" ? 60000 : 10000,
    ),
  });
  if (response.status === 401) return null;
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw Object.assign(new Error(), {
      status: response.status,
      code:
        body?.error?.code ??
        (response.status === 403 ? "forbidden" : undefined),
    });
  }
  return action === "project" ? response.blob() : response.json();
}
function openEmbeddedDiagram() {
  if (
    !embed ||
    opening ||
    retryOpening !== undefined ||
    operator ||
    !latestDisplay?.hasProject ||
    !latestDisplay.access?.username
  )
    return;
  const generation = diagramGeneration;
  opening = true;
  void openDiagram()
    .catch(() => {
      if (generation !== diagramGeneration) return;
      find("#message").textContent = "工程図を開けません。再試行します。";
      retryOpening = setTimeout(() => {
        retryOpening = undefined;
        openEmbeddedDiagram();
      }, 3000);
    })
    .finally(() => {
      opening = false;
      if (generation !== diagramGeneration) openEmbeddedDiagram();
    });
}
function renderDisplay(data) {
  if (embed) {
    const user = data.access?.username;
    const capabilities = JSON.stringify([
      data.access?.ack,
      data.access?.operate,
      data.ackAvailable,
      data.operationDigest,
    ]);
    if (!data.hasProject) {
      show("表示できる工程図がありません。", retry);
      return;
    }
    if (!user) {
      show("登録済みの端末で個人ログインしてください。", retry);
      return;
    }
    if (
      user !== embedUser ||
      capabilities !== embedCapabilities ||
      activeBinding !== data.binding
    ) {
      closeDiagram();
      embedUser = user;
      embedCapabilities = capabilities;
    }
  }
  monitor(data);
  latestDisplay = data;
  renderAlarms();
  view.hidden = !data.hasProject;
  openEmbeddedDiagram();
  if (operator) {
    operator.refresh(data.display, data.alarmDisplay, data.sectionArrays);
    find("#diagram-info").textContent = [
      data.name,
      data.access.username ?? "ログインなし・全操作可",
      operationDigest ? "機器操作可" : "閲覧専用",
      data.display ? find("#updated").textContent : "読取情報なし",
    ].join(" ／ ");
    find("main").hidden = true;
    find("body > header").hidden = true;
    diagram.hidden = false;
  }
}
async function run(action, fields, verifiedStatus) {
  const generation = ++requestGeneration;
  listHeld = true;
  stopDelivery?.();
  stopDelivery = undefined;
  clearTimeout(timer);
  const buttons = document.querySelectorAll("main button");
  for (const button of buttons) button.disabled = true;
  try {
    let data =
      verifiedStatus ??
      (await call(
        action === "refresh" ? (operator ? "monitor" : "status") : action,
        fields,
      ));
    if (generation !== requestGeneration) return;
    if (!data && ["refresh", "login"].includes(action)) {
      show("接続が終了しました。登録状態を確認してください。", reconnect);
      return;
    }
    if (!data && action === "status") {
      data = await call("poll");
      if (!data) data = await call("inspect");
    }
    if (data?.state === "registered" && !data.terminalId)
      data = await call("open");
    if (generation !== requestGeneration) return;
    listHeld = false;
    if (embed && (!data?.access?.username || data.state !== "registered")) {
      show(
        "この端末で /browser を開き、登録と個人ログインを完了してから状態を確認してください。",
        retry,
      );
      return;
    }
    if (!data) {
      show("本体の管理者と照合できる端末名を入力してください。", form);
    } else if (data.state === "registered") {
      terminalId = data.terminalId;
      if (!data.access || !data.hasProject) closeDiagram();
      show(
        "端末登録済み（" +
          data.name +
          "）" +
          (data.loginFailed
            ? "　個人認証を確認できません。再度ログインしてください。"
            : !data.access
              ? "　個人ログイン必須"
              : ""),
        logout,
      );
      if (!data.access) resetHistory();
      login.hidden = !!data.access;
      find("h1").textContent = data.access ? "運転監視" : "個人ログイン";
      if (data.access) {
        login.reset();
        renderDisplay(data);
        stopDelivery = subscribeDisplay({
          initial: data,
          poll: () => call("monitor"),
          stream: readEvents,
          render: renderDisplay,
          denied: (status) => {
            show("端末とセッションを再照合しています。", retry);
            void run("status", undefined, status);
          },
          offline: () => {
            show("通信断：現在値を取得できません。再接続しています。", retry);
            timer = setTimeout(() => run("status"), 5000);
          },
        });
      } else timer = setTimeout(() => run("refresh"), 15000);
    } else if (["approved", "awaiting_approval"].includes(data.state)) {
      number = data.number;
      find("output").textContent = number.slice(0, 3) + " " + number.slice(3);
      confirmButton.hidden = !!data.confirmed;
      show(
        data.confirmed
          ? "本体の承認を待っています。"
          : "本体の登録画面と番号を照合してください。一致しない場合は取り消してください。",
        pending,
      );
      timer = setTimeout(() => run("poll"), 2000);
    } else if (data.state === "closed") {
      show("端末は登録済みです。接続は終了しています。", reconnect);
    } else {
      show("端末の登録は完了しませんでした。再度お申し込みください。", form);
    }
  } catch {
    if (generation !== requestGeneration) return;
    show("現在の状態を取得できません。本体への接続を確認してください。", retry);
    timer = setTimeout(() => run("status"), 5000);
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}
form.onsubmit = (event) => {
  event.preventDefault();
  const name = find("input").value.trim();
  if (name) run("start", { name });
};
login.onsubmit = (event) => {
  event.preventDefault();
  const password = find("#password").value;
  find("#password").value = "";
  run("login", { username: find("#username").value.trim(), password });
};
confirmButton.onclick = () => run("confirm", { number });
find("#cancel").onclick = () => run("cancel");
logout.onclick = () => run("logout");
reconnect.onclick = () => run("open");
retry.onclick = () => run("status");
if (embed) find("#back").hidden = true;
window.addEventListener("pagehide", () => {
  stopDelivery?.();
  clearTimeout(timer);
  closeDiagram();
});
window.addEventListener("pageshow", (event) => {
  if (event.persisted) {
    void run("status");
  }
});
run("status");
