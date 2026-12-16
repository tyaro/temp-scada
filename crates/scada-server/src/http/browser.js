"use strict";
const find = (selector) => document.querySelector(selector);
const form = find("form"),
  pending = find("section"),
  confirmButton = find("#confirm"),
  reconnect = find("#open"),
  logout = find("#logout"),
  retry = find("#retry");
const login = find("#login"),
  overview = find("#overview");
let timer, number, operator, stylesheet;
const diagram = find("#diagram"),
  view = find("#view");
function closeDiagram() {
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
let operationDigest;
function operate(binding, command, request) {
  return call("operation", { binding, command, request }).then((reply) => {
    if (!reply || binding !== activeBinding) throw new Error();
    return reply;
  });
}
async function openDiagram() {
  const binding = activeBinding;
  const access = operationDigest
    ? {
        digest: operationDigest,
        invoke: (command, args) => {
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
  const [module, file] = await Promise.all([
    import("/browser/operator.js"),
    call("project"),
    (stylesheet ??= loadStyle()),
  ]);
  if (!file) throw new Error();
  operator = await module.open(
    find("#canvas"),
    file,
    (message) => {
      find("#diagram-notice").textContent = message;
    },
    access,
  );
}
find("#back").onclick = () => {
  closeDiagram();
  view.focus();
};
find("#picker").onclick = (event) => operator?.picker(event.currentTarget);
view.onclick = () => run("view");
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
  ackAvailable,
  overview: status,
}) {
  if (activeBinding !== binding || operationDigest !== digest) {
    closeDiagram();
    resetHistory();
  }
  operationDigest = digest;
  find("#operations").hidden = !digest;
  activeBinding = binding;
  overview.hidden = false;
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
  const alarms = status.alarms;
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
    const heading = document.createElement("strong");
    heading.textContent =
      row.name +
      "　" +
      (states[row.state] ?? "不明") +
      (row.unavailable ? " ／ 評価不能" : "");
    item.append(
      heading,
      [
        row.message,
        row.severity && "重要度 " + (severity[row.severity] ?? "不明"),
        row.time != null && new Date(row.time).toLocaleString("ja-JP"),
      ]
        .filter(Boolean)
        .join(" ／ "),
    );
    if (access.ack && ackAvailable && binding && row.target) {
      const ack = document.createElement("button");
      ack.textContent = "ACK";
      ack.setAttribute("aria-label", row.name + " を ACK");
      ack.onclick = () => alarmAction("ack", { target: row.target, binding });
      item.append(ack);
    }
    rows.append(item);
  }
  find("#updated").textContent =
    "最終受信 " + new Date().toLocaleTimeString("ja-JP");
}
function show(text, element) {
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
    signal: AbortSignal.timeout(
      action === "operation" && fields.command === "write" ? 60000 : 10000,
    ),
  });
  if (response.status === 401) return null;
  if (!response.ok) throw new Error();
  return action === "project" ? response.blob() : response.json();
}
async function run(action, fields) {
  clearTimeout(timer);
  const buttons = document.querySelectorAll("main button");
  for (const button of buttons) button.disabled = true;
  try {
    if (action === "view") {
      await openDiagram();
      action = "refresh";
    }
    let data = await call(
      action === "refresh" ? (operator ? "monitor" : "status") : action,
      fields,
    );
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
    if (!data) {
      show("本体の管理者と照合できる端末名を入力してください。", form);
    } else if (data.state === "registered") {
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
        monitor(data);
        view.hidden = !data.hasProject;
        if (operator) {
          operator.refresh(data.display, data.alarmDisplay);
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
      timer = setTimeout(() => run("refresh"), data.access ? 5000 : 15000);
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
    show("現在の状態を取得できません。本体への接続を確認してください。", retry);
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
run("status");
