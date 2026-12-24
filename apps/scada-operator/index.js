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
    if (event?.type === "screens") {
      if (typeof event.projectId === "string" && Array.isArray(event.screens))
        options.onScreens?.({
          projectId: event.projectId,
          screens: event.screens.map(
            ({ id, name, nameTranslations, templateId }) => ({
              id,
              name,
              ...(nameTranslations && { nameTranslations }),
              templateId,
            }),
          ),
        });
      return;
    }
    if (
      !event ||
      typeof event.projectId !== "string" ||
      typeof event.screenId !== "string"
    )
      return;
    const { type, projectId, screenId, kind, targetId } = event;
    if (
      (type === "section-select" || type === "section-clear") &&
      typeof event.objectId === "string" &&
      Number.isInteger(event.section) &&
      event.section >= 1 &&
      event.section <= 150 &&
      (event.acquisition === null || typeof event.acquisition === "string") &&
      (event.cargo === null ||
        (typeof event.cargo?.date === "string" &&
          typeof event.cargo?.number === "string"))
    ) {
      const { objectId, section, acquisition, cargo } = event;
      options.onEvent?.({
        type,
        projectId,
        screenId,
        objectId,
        section,
        acquisition,
        cargo: cargo && { date: cargo.date, number: cargo.number },
      });
      return;
    }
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

// Pass the current selection again when each asynchronous detail response arrives.
export function matchesSectionDetail(requested, current, detail) {
  return (
    !!requested?.cargo &&
    requested === current &&
    requested.type === "section-select" &&
    !!requested.acquisition &&
    requested.cargo.date === detail?.date &&
    requested.cargo.number === detail?.number
  );
}
