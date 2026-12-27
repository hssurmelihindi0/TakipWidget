// TakipWidget içerik betiği: sohbet sayfasında çalışır.
// - Açık sohbetin kimliğini ve başlığını arka plana bildirir.
// - claude.ai'de plan kullanımını (5 saatlik / haftalık %) sitenin kendi API'sinden, oturum çereziyle okur.
// - Açılır pencere "Devret" dediğinde sayfadaki mesajları çıkarır.
// Hiçbir veri TakipWidget'ın yerel köprüsü (127.0.0.1) dışına gönderilmez.

(() => {
  const host = location.hostname;
  const SITE = host === "claude.ai" ? "claude_web" : host === "chatgpt.com" ? "chatgpt_web" : "gemini_web";
  const api = globalThis.browser ?? globalThis.chrome;

  function conversationId() {
    const p = location.pathname;
    const m =
      SITE === "claude_web" ? p.match(/^\/chat\/([0-9a-f-]{8,})/) :
      SITE === "chatgpt_web" ? p.match(/\/c\/([0-9a-zA-Z-]{8,})/) :
      p.match(/^\/app\/([0-9a-zA-Z_-]{6,})/);
    return m ? m[1] : null;
  }

  function title() {
    return document.title.replace(/\s*[-–|]\s*(Claude|ChatGPT|Gemini).*$/i, "").trim() || null;
  }

  // ---- mesaj çıkarma (site arayüzleri değiştikçe seçiciler güncellenmeli) ----
  const SELECTORS = {
    claude_web: [
      ['[data-testid="user-message"]', "user"],
      [".font-claude-response, .font-claude-message, [data-testid=\"assistant-message\"]", "assistant"],
    ],
    chatgpt_web: [
      ['[data-message-author-role="user"]', "user"],
      ['[data-message-author-role="assistant"]', "assistant"],
    ],
    gemini_web: [
      ["user-query .query-text, user-query", "user"],
      ["model-response message-content, model-response .markdown", "assistant"],
    ],
  };

  function extractMessages() {
    const found = [];
    for (const [sel, role] of SELECTORS[SITE]) {
      document.querySelectorAll(sel).forEach((el) => {
        // İç içe eşleşmeleri ele (dış öğe yeterli).
        if (found.some((f) => f.el.contains(el) || el.contains(f.el))) return;
        const text = (el.innerText || "").trim();
        if (text) found.push({ el, role, text });
      });
    }
    found.sort((a, b) => (a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1));
    if (found.length) return found.map(({ role, text }) => ({ role, text, ts: null }));
    // Yedek: seçiciler tutmazsa ana içerik metni tek parça olarak.
    const main = document.querySelector("main") || document.body;
    const text = (main.innerText || "").trim();
    return text ? [{ role: "user", text: "[Sayfa metni — mesajlar ayrıştırılamadı]\n\n" + text.slice(-60000), ts: null }] : [];
  }

  // ---- claude.ai plan kullanımı ----
  async function claudeUsage() {
    try {
      const orgs = await fetch("/api/organizations", { credentials: "include" }).then((r) => (r.ok ? r.json() : []));
      const org = (Array.isArray(orgs) ? orgs : []).find((o) => (o.capabilities || []).includes("chat")) || orgs[0];
      if (!org?.uuid) return { account: null, windows: [] };
      const caps = org.capabilities || [];
      const plan = caps.includes("claude_max") ? "Max" : caps.includes("claude_pro") ? "Pro" : caps.includes("raven") ? "Team/Enterprise" : null;
      const acct = await fetch("/api/account", { credentials: "include" }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
      const info = { email: acct?.email_address || null, plan, org: org.name || null };
      const u = await fetch(`/api/organizations/${org.uuid}/usage`, { credentials: "include" }).then((r) => (r.ok ? r.json() : null));
      if (!u) return { account: org.uuid.slice(0, 8), windows: [], ...info };
      const map = [
        ["five_hour", "five_hour", null],
        ["seven_day", "weekly", null],
        ["seven_day_opus", "weekly", "Opus"],
        ["seven_day_sonnet", "weekly", "Sonnet"],
      ];
      const windows = [];
      for (const [key, kind, label] of map) {
        const w = u[key];
        if (w && typeof w.utilization === "number") {
          windows.push({ kind, label, used_percent: w.utilization, resets_at: w.resets_at || null });
        }
      }
      return { account: org.uuid.slice(0, 8), windows, ...info };
    } catch {
      return { account: null, windows: [] };
    }
  }

  let lastUsageAt = 0;
  let cachedUsage = { account: null, windows: [] };

  async function report() {
    if (SITE === "claude_web" && Date.now() - lastUsageAt > 5 * 60 * 1000) {
      cachedUsage = await claudeUsage();
      lastUsageAt = Date.now();
    }
    const id = conversationId();
    api.runtime.sendMessage({
      type: "state",
      site: SITE,
      account: cachedUsage.account,
      email: cachedUsage.email || null,
      plan: cachedUsage.plan || null,
      org: cachedUsage.org || null,
      windows: cachedUsage.windows,
      session: id ? { id, title: title(), url: location.href, open: true, last_activity: new Date().toISOString() } : null,
    }).catch?.(() => {});
  }

  api.runtime.onMessage.addListener((msg, _sender, reply) => {
    if (msg?.type === "extract") {
      reply({ site: SITE, session_id: conversationId() || "sayfa-" + Date.now(), title: title(), url: location.href, messages: extractMessages() });
    }
    return false;
  });

  // ---- widget'tan gelen mesajı sohbete yaz ve gönder ----
  const COMPOSER = {
    claude_web: ['div[contenteditable="true"].ProseMirror', 'div[contenteditable="true"]'],
    chatgpt_web: ["#prompt-textarea", 'div[contenteditable="true"]', "textarea"],
    gemini_web: ["rich-textarea .ql-editor", 'div[contenteditable="true"]', "textarea"],
  };
  const SEND = {
    claude_web: ['button[aria-label*="Send" i]', 'button[aria-label*="Gönder" i]'],
    chatgpt_web: ['button[data-testid="send-button"]', 'button[aria-label*="Send" i]'],
    gemini_web: ["button.send-button", 'button[aria-label*="Send" i]', 'button[aria-label*="Gönder" i]'],
  };
  const pick = (list) => list.map((q) => document.querySelector(q)).find(Boolean);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  async function typeAndSend(text) {
    const box = pick(COMPOSER[SITE]);
    if (!box) throw new Error("mesaj kutusu bulunamadı");
    box.focus();
    if (box instanceof HTMLTextAreaElement) {
      const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
      set.call(box, text);
      box.dispatchEvent(new Event("input", { bubbles: true }));
    } else {
      document.execCommand("selectAll", false);
      document.execCommand("insertText", false, text);
    }
    // Gönder düğmesi etkinleşene kadar kısa bekle.
    for (let i = 0; i < 20; i++) {
      await sleep(150);
      const btn = pick(SEND[SITE]);
      if (btn && !btn.disabled) { btn.click(); return; }
    }
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, bubbles: true }));
  }

  let busy = false;
  async function pollOutbox() {
    const id = conversationId();
    if (!id || busy) return;
    busy = true;
    try {
      const msgs = await api.runtime.sendMessage({ type: "outbox", site: SITE, session: id });
      for (const m of msgs || []) {
        try { await typeAndSend(m.text); } catch (e) { console.warn("TakipWidget:", e); }
        await sleep(1500);
      }
    } catch { /* widget kapalı */ }
    busy = false;
  }
  setInterval(pollOutbox, 5000);

  // Sayfa içi gezinmeyi (SPA) yakala.
  let lastUrl = location.href;
  setInterval(() => {
    if (location.href !== lastUrl) {
      lastUrl = location.href;
      report();
    }
  }, 2000);
  setInterval(report, 60 * 1000);
  report();
})();
