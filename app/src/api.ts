// Masaüstünde Tauri üzerinden, telefonda (aynı ağ) HTTP üzerinden çalışan ortak API katmanı.
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";

export const isDesktop = !!(window as any).__TAURI_INTERNALS__;

const TOKEN_KEY = "takip-lan-token";

/** QR koddaki `#k=` anahtarını sakla ve adres çubuğundan sil. */
function lanToken(): string {
  const m = location.hash.match(/k=([0-9a-f]{32,})/);
  if (m) {
    localStorage.setItem(TOKEN_KEY, m[1]);
    history.replaceState(null, "", location.pathname);
  }
  return localStorage.getItem(TOKEN_KEY) ?? "";
}

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isDesktop) return tauriInvoke<T>(cmd, args);
  const r = await fetch(`/api/${cmd}`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Takip-Token": lanToken() },
    body: JSON.stringify(args ?? {}),
  });
  const body = await r.json().catch(() => null);
  if (!r.ok) throw new Error(body?.error ?? `HTTP ${r.status}`);
  return body as T;
}

type Handler<T> = (e: { payload: T }) => void;

// Telefonda olay yerine düzenli sorgu: olay adı → o durumu getiren komut.
const POLL: Record<string, string> = {
  snapshot: "snapshot",
  sync: "sync_status",
  incoming: "incoming_handoffs",
  triggers: "pending_triggers",
  chats: "chat_results",
  reminders: "reminders",
};
const handlers: Record<string, Handler<any>[]> = {};
let polling = false;

function startPolling() {
  if (polling) return;
  polling = true;
  const last: Record<string, string> = {};
  const tick = async () => {
    for (const [ev, cmd] of Object.entries(POLL)) {
      if (!handlers[ev]?.length) continue;
      try {
        const v = await invoke<unknown>(cmd);
        const key = JSON.stringify(v);
        if (key !== last[ev]) {
          last[ev] = key;
          handlers[ev].forEach((h) => h({ payload: v }));
        }
      } catch { /* bağlantı koptu; sonraki turda dene */ }
    }
  };
  setInterval(tick, 4000);
}

export async function listen<T>(event: string, cb: Handler<T>): Promise<void> {
  if (isDesktop) {
    await tauriListen<T>(event, cb);
    return;
  }
  (handlers[event] ??= []).push(cb);
  startPolling();
}

/** Telefonda: anahtar yoksa ya da geçersizse gösterilecek mesaj. */
export function hasLanToken(): boolean {
  return isDesktop || !!lanToken();
}
