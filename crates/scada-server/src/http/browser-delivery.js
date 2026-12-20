// One owner for the two transports. A full read stays live until the
// subscription has actually delivered an acceptable snapshot.
export function subscribeDisplay({
  poll,
  stream,
  initial,
  render,
  offline,
  denied,
}) {
  let state = initial,
    generation = 0,
    stopped = false,
    streaming = false;
  let pollTimer, retryTimer, controller;
  function stop() {
    stopped = true;
    generation++;
    clearTimeout(pollTimer);
    clearTimeout(retryTimer);
    controller?.abort();
  }
  function accept(full, number) {
    if (
      full.binding !== state.binding ||
      (state.instanceId && full.instanceId !== state.instanceId)
    ) {
      stop();
      denied();
      return false;
    }
    if (!Number.isSafeInteger(number) || number < (state.sample ?? 0))
      return false;
    state = { ...full, sample: number };
    render(state);
    return true;
  }
  async function refresh() {
    const started = generation;
    try {
      const data = await poll();
      if (stopped || started !== generation) return;
      if (!data?.access) {
        stop();
        denied(data);
        return;
      }
      accept(data, data.sample);
    } catch {
      if (!stopped && started === generation) {
        stop();
        offline();
      }
    } finally {
      if (!stopped && started === generation && !streaming) {
        pollTimer = setTimeout(refresh, 5000);
      }
    }
  }
  async function connect() {
    const connection = new AbortController();
    controller = connection;
    try {
      await stream(connection, (packet) => {
        if (stopped || connection.signal.aborted) return;
        if (packet.full) {
          const {
            full,
            sample,
            binding,
            access,
            operationDigest,
            ackAvailable,
          } = packet;
          const data = {
            name: state.name,
            ...full,
            binding,
            access,
            operationDigest: operationDigest ?? undefined,
            ackAvailable,
          };
          if (!accept(data, sample)) throw new Error("stale snapshot");
          if (!streaming) {
            generation++;
            clearTimeout(pollTimer);
            streaming = true;
          }
        } else if (streaming && packet.alive === state.sample) {
          return;
        } else if (
          streaming &&
          packet.base === state.sample &&
          packet.sample === packet.base + 1
        ) {
          for (const [path, ...value] of packet.changes) {
            let target = state;
            for (const part of path.slice(0, -1)) {
              if (!Object.hasOwn(target, part))
                throw new Error("missing patch base");
              target = target[part];
            }
            const key = path.at(-1);
            if (value.length)
              Object.defineProperty(target, key, {
                value: value[0],
                writable: true,
                enumerable: true,
                configurable: true,
              });
            else delete target[key];
          }
          state.sample = packet.sample;
          render(state);
        } else throw new Error("missing snapshot");
      });
    } catch {
      // The first full read and a reconnect both use the polling path below.
    } finally {
      connection.abort();
      if (!stopped) {
        if (streaming) {
          streaming = false;
          generation++;
          void refresh();
        }
        retryTimer = setTimeout(connect, 5000);
      }
    }
  }
  void refresh();
  void connect();
  return stop;
}

// The server emits one JSON data line per SSE event. Bound time to the
// first complete event as well as the gap between subsequent events.
export async function readEvents(controller, receive) {
  let deadline;
  function arm() {
    clearTimeout(deadline);
    deadline = setTimeout(() => controller.abort(), 8000);
  }
  arm();
  try {
    const res = await fetch("/api/v1/browser", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify({ action: "subscribe" }),
      signal: controller.signal,
      redirect: "error",
    });
    if (
      !res.ok ||
      !res.headers.get("content-type")?.startsWith("text/event-stream")
    )
      throw new Error();
    const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += value;
      let end;
      while ((end = buffer.indexOf("\n\n")) !== -1) {
        const event = buffer.slice(0, end);
        buffer = buffer.slice(end + 2);
        if (!event.startsWith("data:")) continue;
        receive(JSON.parse(event.slice(5)));
        arm();
      }
    }
  } finally {
    clearTimeout(deadline);
  }
}
