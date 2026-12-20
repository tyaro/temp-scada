export function mountOperator(target, options = {}) {
  const doc = target.ownerDocument;
  const win = doc.defaultView;
  if (!win || win.location.protocol !== "https:")
    throw new Error("An HTTPS document is required.");
  const origin = win.location.origin;
  const url = new URL("/browser/embed/v1", origin);
  for (const [key, value] of Object.entries({
    screen: options.screenId,
    theme: options.theme,
    locale: options.locale,
  })) {
    if (value) url.searchParams.set(key, value);
  }
  const frame = doc.createElement("iframe");
  frame.src = url.href;
  frame.title = options.locale === "en" ? "Process diagram" : "工程図";
  frame.style.cssText = "display:block;width:100%;height:100%;border:0";
  function receive(message) {
    if (
      message.origin !== origin ||
      message.source !== frame.contentWindow ||
      message.data?.protocol !== "banto-scada/operator-v1"
    )
      return;
    const event = message.data.event;
    if (
      !event ||
      typeof event.projectId !== "string" ||
      typeof event.screenId !== "string"
    )
      return;
    const { type, projectId, screenId, kind, targetId } = event;
    if (type === "screen") options.onEvent?.({ type, projectId, screenId });
    else if (
      (type === "popup-open" || type === "popup-close") &&
      (kind === "screen" || kind === "equipment") &&
      typeof targetId === "string"
    )
      options.onEvent?.({ type, projectId, screenId, kind, targetId });
  }
  target.append(frame);
  win.addEventListener("message", receive);
  return {
    destroy() {
      win.removeEventListener("message", receive);
      frame.remove();
    },
  };
}
