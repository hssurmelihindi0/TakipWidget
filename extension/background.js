// TakipWidget arka plan betiği: içerik betiklerinden gelen durumu toplayıp yerel köprüye iletir.
const api = globalThis.browser ?? globalThis.chrome;
const BRIDGE = "http://127.0.0.1:47821";
const SITES = { "claude.ai": "claude_web", "chatgpt.com": "chatgpt_web", "gemini.google.com": "gemini_web" };

async function token() {
  const { token } = await api.storage.local.get("token");
  return token || "";
}

async function bridge(path, body) {
  const t = await token();
  if (!t) throw new Error("Eşleştirme anahtarı girilmemiş (eklenti ayarları).");
  const r = await fetch(BRIDGE + path, {
    method: body === undefined ? "GET" : "POST",
    headers: { "Content-Type": "application/json", "X-Takip-Token": t },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(data.error || `Köprü hatası ${r.status}`);
  return data;
}

// Site başına son bilinen kota (içerik betiği her sekmeden gönderir).
const usage = {};

/** Açık sekmelerdeki sohbetlerden oturum listesi. */
async function openSessions(site) {
  const tabs = await api.tabs.query({});
  const out = [];
  for (const t of tabs) {
    try {
      const u = new URL(t.url || "");
      if (SITES[u.hostname] !== site) continue;
      const p = u.pathname;
      const m = p.match(/^\/chat\/([0-9a-f-]{8,})/) || p.match(/\/c\/([0-9a-zA-Z-]{8,})/) || p.match(/^\/app\/([0-9a-zA-Z_-]{6,})/);
      if (!m) continue;
      out.push({
        id: m[1],
        title: (t.title || "").replace(/\s*[-–|]\s*(Claude|ChatGPT|Gemini).*$/i, "").trim() || null,
        url: t.url,
        open: true,
        last_activity: t.lastAccessed ? new Date(t.lastAccessed).toISOString() : new Date().toISOString(),
      });
    } catch {}
  }
  return out;
}

const seen = new Set();
async function pushSite(site) {
  const u = usage[site] || { account: null, windows: [] };
  const sessions = await openSessions(site);
  // Hiç kullanılmamış siteyi widget'ta boş kart olarak gösterme.
  if (!seen.has(site) && !sessions.length && !u.windows.length) return;
  seen.add(site);
  await bridge("/v1/web-state", { site, account: u.account, email: u.email, plan: u.plan, org: u.org, windows: u.windows, sessions });
}

api.runtime.onMessage.addListener((msg, sender, reply) => {
  if (msg?.type === "state") {
    if (msg.windows?.length || !usage[msg.site]) usage[msg.site] = { account: msg.account, email: msg.email, plan: msg.plan, org: msg.org, windows: msg.windows || [] };
    pushSite(msg.site).catch(() => {});
    return false;
  }
  if (msg?.type === "outbox") {
    const q = `?site=${encodeURIComponent(msg.site)}&session=${encodeURIComponent(msg.session)}`;
    bridge("/v1/outbox" + q).then((d) => reply(Array.isArray(d) ? d : []), () => reply([]));
    return true;
  }
  if (msg?.type === "ping") {
    bridge("/v1/ping").then((d) => reply({ ok: true, ...d }), (e) => reply({ ok: false, error: String(e.message || e) }));
    return true;
  }
  if (msg?.type === "targets") {
    bridge("/v1/targets").then((d) => reply({ ok: true, targets: d }), (e) => reply({ ok: false, error: String(e.message || e) }));
    return true;
  }
  if (msg?.type === "handoff") {
    bridge("/v1/handoff", msg.payload).then((d) => reply({ ok: true, ...d }), (e) => reply({ ok: false, error: String(e.message || e) }));
    return true;
  }
  return false;
});

// Sekmeler kapanınca da listeyi güncel tut.
api.alarms.create("takip-sync", { periodInMinutes: 1 });
api.alarms.onAlarm.addListener(() => {
  for (const site of Object.values(SITES)) pushSite(site).catch(() => {});
});
