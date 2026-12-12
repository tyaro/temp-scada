"use strict";
const find = (selector) => document.querySelector(selector);
const form = find("form"),
  pending = find("section"),
  confirmButton = find("#confirm"),
  reconnect = find("#open"),
  logout = find("#logout"),
  retry = find("#retry");
let timer, number;
function show(text, element) {
  find("#message").textContent = text;
  for (const node of [form, pending, reconnect, logout, retry])
    node.hidden = node !== element;
}
async function call(action, fields = {}) {
  const response = await fetch("/api/v1/browser", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ action, ...fields }),
    redirect: "error",
    signal: AbortSignal.timeout(10000),
  });
  if (response.status === 401) return null;
  if (!response.ok) throw new Error();
  return response.json();
}
async function run(action, fields) {
  clearTimeout(timer);
  const buttons = document.querySelectorAll("button");
  for (const button of buttons) button.disabled = true;
  try {
    let data = await call(action === "refresh" ? "status" : action, fields);
    if (!data && action === "refresh") {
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
      const mode =
        data.mode === "fullOperationWithoutLogin"
          ? "ログインなしで全操作"
          : "個人ログイン必須";
      show(
        "端末登録済み（" +
          data.name +
          "）。本体の設定は「" +
          mode +
          "」です。現在の版では運転画面を利用できません。",
        logout,
      );
      timer = setTimeout(() => run("refresh"), 15000);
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
    show(
      "登録状態を確認できません。本体への接続と申込状況を確認してください。",
      retry,
    );
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}
form.onsubmit = (event) => {
  event.preventDefault();
  const name = find("input").value.trim();
  if (name) run("start", { name });
};
confirmButton.onclick = () => run("confirm", { number });
find("#cancel").onclick = () => run("cancel");
logout.onclick = () => run("logout");
reconnect.onclick = () => run("open");
retry.onclick = () => run("status");
run("status");
