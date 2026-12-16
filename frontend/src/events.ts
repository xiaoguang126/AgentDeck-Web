// Browser-side replacement for Tauri's event bus: one SSE connection shared by
// every listener, reconnecting automatically.

type Handler = (payload: unknown) => void;

const handlers = new Map<string, Set<Handler>>();
let source: EventSource | null = null;
const attached = new Set<string>();

function ensureSource() {
  if (source) return;
  source = new EventSource("/api/events");
}

function attach(name: string) {
  if (!source || attached.has(name)) return;
  attached.add(name);
  source.addEventListener(name, (event) => {
    let payload: unknown = null;
    try {
      payload = JSON.parse((event as MessageEvent).data);
    } catch {
      return;
    }
    for (const handler of handlers.get(name) ?? []) handler(payload);
  });
}

export function listen<T>(
  name: string,
  callback: (event: { payload: T }) => void,
): Promise<() => void> {
  ensureSource();
  const handler: Handler = (payload) => callback({ payload: payload as T });
  if (!handlers.has(name)) handlers.set(name, new Set());
  handlers.get(name)!.add(handler);
  attach(name);
  return Promise.resolve(() => {
    handlers.get(name)?.delete(handler);
  });
}
