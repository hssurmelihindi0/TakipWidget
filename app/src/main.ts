import { invoke, listen, isDesktop, hasLanToken } from "./api";
import { confirm as dialogConfirm } from "@tauri-apps/plugin-dialog";

/** Onay sorusu. Tauri WebView'de window.confirm() hep false döner; masaüstünde dialog eklentisi kullanılır. */
async function ask(msg: string): Promise<boolean> {
  if (!isDesktop) return window.confirm(msg);
  // Onay penceresi odağı alınca widget "odak kaybında gizle" ile kaybolmasın.
  await invoke("set_modal", { open: true });
  try { return await dialogConfirm(msg, { title: "Takip", kind: "warning", okLabel: "Evet", cancelLabel: "Vazgeç" }); }
  catch (e) { say(`Onay penceresi açılamadı: ${e}`); return false; }
  finally { await invoke("set_modal", { open: false }); }
}

// ---- Rust tarafındaki tiplerin karşılığı ----
type WindowKind = "five_hour" | "weekly" | "daily" | "other";
interface LimitWindow {
  provider: string; account: string | null; kind: WindowKind; label: string | null;
  used_percent: number | null; tokens_used: number | null;
  resets_at: string | null; source: string; observed_at: string;
}
interface SessionInfo {
  provider: string; id: string; title: string | null; cwd: string | null;
  origin: string | null; model: string | null; started_at: string | null;
  last_activity: string | null; active: boolean;
}
interface AccountInfo {
  email: string | null; name: string | null; plan: string | null; org: string | null; auth: string | null;
  account_id: string | null; details: [string, string][]; note: string | null;
}
interface ProviderStatus {
  id: string; name: string; profile_id: string; profile_label: string; installed: boolean; account: AccountInfo | null;
  windows: LimitWindow[]; sessions: SessionInfo[]; error: string | null;
}
interface Snapshot { device: string; taken_at: string; providers: ProviderStatus[] }
type Mode = "manual" | "notify" | "auto";
interface Settings {
  handoff_mode: Mode; handoff_threshold: number; handoff_order: string[];
  auto_handoff: AutoHandoffSettings;
  refresh_seconds: number; always_on_top: boolean;
  window_position: "remember" | "top_right" | "bottom_right"; hide_on_blur: boolean; shortcut: string;
  compact: boolean; theme: "system" | "light" | "dark"; font_size: "small" | "normal" | "large"; opacity: number;
  default_profiles: Record<string, string>; gemini_daily_limit: number | null;
  sync: SyncSettings | null;
  sync_account_details: boolean;
  reminder: { enabled: boolean; five_hour: ReminderRule; weekly: ReminderRule };
  lan: { enabled: boolean; port: number };
  advice: AdviceSettings;
  onboarded: boolean; card_order: string[]; pinned_cards: string[];
  notifications: NotificationSettings;
}
interface NotificationSettings {
  enabled: boolean; thresholds: boolean; threshold_percents: number[]; reset: boolean; context: boolean; unused: boolean;
  quiet: { enabled: boolean; start_minute: number; end_minute: number };
}
const hhmm = (m: number) => `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
const minutesOf = (v: string, fallback: number) => {
  const [h, m] = v.split(":").map(Number);
  return Number.isFinite(h) && Number.isFinite(m) ? h * 60 + m : fallback;
};
type AutoMode = "off" | "suggest" | "auto";
interface AutoHandoffSettings { mode: AutoMode; threshold_percent: number; minutes_left: number; targets: string[] }
interface AutoDecision {
  session_key: string; at: string; from_profile: string; from_label: string; session_id: string; session_title: string | null;
  window: string; used_percent: number; eta_minutes: number | null; to_profile: string | null; to_label: string | null;
  reason: string; outcome: "pending" | "suggested" | "handed_off" | "failed" | "no_target"; detail: string | null;
}
interface SyncCheck { ok: boolean; kind: string; message: string; missing: string[] }
interface DetectedTool { provider: string; name: string; installed: boolean; account: AccountInfo | null }
interface AdviceSettings {
  context_info_percent: number; context_warn_percent: number;
  heavy_session_tokens: number; heavy_session_share_percent: number;
}
interface Advice {
  id: string; kind: "context_full" | "heavy_session" | "quota_burn" | "unused_quota"; severity: "info" | "warn";
  title: string; detail: string; session_ref: { provider: string; id: string; profile_id: string } | null;
  action: "new_chat" | "handoff" | null;
}
type Backend = "supabase" | "postgres" | "mssql" | "mongo";
interface MssqlSettings { server: string; port: number; database: string; user: string; password: string; connection_string: string; trust_server_certificate: boolean }
interface SyncSettings { backend: Backend; supabase_url: string; supabase_anon_key: string; postgres_url: string; workspace: string; mssql?: MssqlSettings; mongo?: { uri: string; database: string } }
interface ReminderRule { enabled: boolean; before_minutes: number; min_remaining_percent: number }
interface ChatEntry {
  id: string; session_id: string; profile_id: string; device_id: string | null; kind: string; text: string | null;
  pending: boolean; ok: boolean; output: string | null; error: string | null; at: string;
}
interface LanInfo { enabled: boolean; running: boolean; port: number; url: string | null; qr_svg: string | null; error: string | null }
interface Profile { id: string; provider: string; name: string; home: string | null }
interface Trigger {
  key: string; from_profile: string; from_label: string; window: string; used_percent: number;
  session_id: string | null; session_title: string | null; cwd: string | null;
  to_profile: string | null; to_label: string | null;
}
interface RemoteWindow {
  provider: string; profile: string; account: string | null; kind: WindowKind | string; label: string | null;
  used_percent: number | null; tokens_used: number | null; resets_at: string | null; observed_at: string | null;
}
interface RemoteSession {
  provider: string; profile: string; session_id: string; title: string | null; cwd: string | null;
  origin: string | null; active: boolean; last_activity: string | null;
}
interface DeviceProfile { id: string; label: string; available: boolean }
interface RemoteDevice {
  id: string; name: string; os: string | null; app_version: string | null; last_seen: string;
  online: boolean; this_device: boolean; windows: RemoteWindow[]; sessions: RemoteSession[]; profiles: DeviceProfile[];
}
interface RemoteHandoff {
  id: string; from_device_id: string; to_device_id: string; from_provider: string; from_profile: string;
  session_id: string; session_title: string | null; to_profile: string; cwd: string | null; status: string;
}
interface SyncStatus {
  configured: boolean; signed_in: boolean; email: string | null; last_sync: string | null;
  error: string | null; devices: RemoteDevice[]; has_key: boolean; backend?: Backend;
}
interface HandoffResult { id: string; package_path: string; to_profile: string; launched: boolean }
interface Row { provider: string; model: string; calls: number; input: number; output: number; cache_read: number; cache_write: number }
interface MonthlyReport {
  month: string; by_model: Row[]; top_projects: [string, number][];
  by_hour: number[]; near_limit_days: [string, string, number][]; recommendations: string[];
}

const PROVIDER_NAME: Record<string, string> = {
  claude_code: "Claude Code", codex: "Codex", antigravity: "Antigravity", gemini: "Gemini CLI", opencode: "OpenCode",
  claude_web: "claude.ai", chatgpt_web: "ChatGPT (web)", gemini_web: "Gemini (web)",
};
const isWeb = (provider: string) => provider.endsWith("_web");

// ---- durum ----
let snap: Snapshot | null = null;
let settings: Settings | null = null;
let profiles: Profile[] = [];
let triggers: Trigger[] = [];
let sync: SyncStatus | null = null;
let incoming: RemoteHandoff[] = [];
let chats: ChatEntry[] = [];
let advice: Advice[] | null = null;
const HIDDEN_KEY = "takip-hidden-advice";
const hiddenAdvice = (): string[] => { try { return JSON.parse(localStorage.getItem(HIDDEN_KEY) ?? "[]"); } catch { return []; } };
// Sohbetler sayfası durumu (yeniden çizimde kaybolmasın).
const composerOpen = new Set<string>();
const drafts = new Map<string, string>();
let chatQuery = "";
let chatFilter: "active" | "all" = "all";
let otpEmail = "";
let tab = "usage";
const view = document.getElementById("view")!;
const statusEl = document.getElementById("status")!;
const mini = document.getElementById("mini")!;

const KIND_LABEL: Record<WindowKind, string> = { five_hour: "5 saatlik", weekly: "Haftalık", daily: "Günlük", other: "Kota" };
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
const fmtTok = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(0)}K` : `${n}`);
const say = (s: string) => (statusEl.textContent = s);

function countdown(iso: string | null): string {
  if (!iso) return "";
  const ms = new Date(iso).getTime() - Date.now();
  if (ms <= 0) return "sıfırlandı";
  const m = Math.floor(ms / 60000), d = Math.floor(m / 1440), h = Math.floor((m % 1440) / 60);
  return d > 0 ? `${d}g ${h}s` : `${h}s ${m % 60}dk`;
}
function ago(iso: string | null): string {
  if (!iso) return "";
  const m = Math.round((Date.now() - new Date(iso).getTime()) / 60000);
  return m < 1 ? "şimdi" : m < 60 ? `${m} dk önce` : m < 1440 ? `${Math.round(m / 60)} sa önce` : `${Math.round(m / 1440)} gün önce`;
}
const threshold = () => settings?.handoff_threshold ?? 90;
const profileTitle = (p: Profile) => `${PROVIDER_NAME[p.provider] ?? p.provider}${p.home ? ` · ${p.name}` : ""}`;
const statusTitle = (p: ProviderStatus) => `${p.name}${p.profile_label !== "varsayılan" ? ` · ${p.profile_label}` : ""}`;

// ---- görünüm ----
const FONT_SCALE = { small: "0.9", normal: "1", large: "1.15" };
const prefersLight = window.matchMedia("(prefers-color-scheme: light)");
function applyAppearance() {
  const theme = settings?.theme ?? "system";
  const root = document.documentElement;
  root.dataset.theme = theme === "system" ? (prefersLight.matches ? "light" : "dark") : theme;
  root.style.setProperty("--fs", FONT_SCALE[settings?.font_size ?? "normal"]);
  // Saydamlık ve kompakt mod yalnızca masaüstü penceresi içindir.
  root.style.setProperty("--alpha", String(isDesktop ? (settings?.opacity ?? 100) / 100 : 1));
  document.body.classList.toggle("compact", isDesktop && !!settings?.compact && !wiz);
  renderMini();
}
prefersLight.addEventListener("change", applyAppearance);

const SHORT_NAME: Record<string, string> = {
  claude_code: "Claude", codex: "Codex", antigravity: "Antigr.", gemini: "Gemini", opencode: "OpenCode",
  claude_web: "claude.ai", chatgpt_web: "ChatGPT", gemini_web: "Gemini w.",
};
/** Her araç için kısa ad ve en dolu (henüz sıfırlanmamış) pencerenin yüzdesi. */
function renderMini() {
  if (!document.body.classList.contains("compact")) return;
  const items = (snap?.providers ?? []).filter((p) => p.installed || p.windows.length).map((p) => {
    const used = p.windows.filter((w) => !w.resets_at || new Date(w.resets_at).getTime() > Date.now())
      .map((w) => w.used_percent).filter((v): v is number => v != null);
    const pct = used.length ? Math.max(...used) : null;
    const cls = pct == null ? "" : pct >= threshold() ? "bad" : pct >= 70 ? "warn" : "";
    const name = `${SHORT_NAME[p.id] ?? p.name}${p.profile_label !== "varsayılan" ? ` ${p.profile_label}` : ""}`;
    return `<div class="mi" title="${esc(statusTitle(p))}">
      <div class="r"><span>${esc(name)}</span><b>${pct == null ? "–" : `${pct.toFixed(0)}%`}</b></div>
      <div class="bar ${pct == null ? "unknown" : ""}"><i class="${cls}" style="width:${Math.min(pct ?? 0, 100)}%"></i></div></div>`;
  }).join("");
  const alarm = triggers.length + incoming.length > 0;
  mini.innerHTML = (items || `<span class="muted">${snap ? "Araç yok" : "Yükleniyor…"}</span>`)
    + `<button class="${alarm ? "alarm" : ""}" title="${alarm ? "Bekleyen uyarı var — aç" : "Geniş mod"}">${alarm ? "!" : "▢"}</button>`;
  mini.querySelector("button")!.onclick = () => setCompact(false);
}

async function setCompact(compact: boolean) {
  try { await invoke("set_compact", { compact }); } catch (e) { return say(`Mod değiştirilemedi: ${e}`); }
  if (settings) settings = { ...settings, compact };
  applyAppearance();
  if (!compact) render();
}

// ---- devir ----
async function handoff(from: string, session: string, to: string, triggerKey?: string) {
  say("Devir paketi hazırlanıyor…");
  try {
    const r = await invoke<HandoffResult>("do_handoff", { fromProfile: from, sessionId: session, toProfile: to, triggerKey: triggerKey ?? null });
    const toP = profiles.find((p) => p.id === to);
    const name = toP ? profileTitle(toP) : to;
    say(r.launched ? `Devredildi → ${name}. Paket: ${r.package_path}` : `Paket yazıldı ama terminal açılamadı: ${r.package_path}`);
  } catch (e) {
    say(`Devir başarısız: ${e}`);
  }
}

function targetOptions(excludeProfile: string, selected?: string | null): string {
  // Önerilen hedef yoksa ya da artık yoksa sessizce ilk profili seçme: "Hedef seç".
  const known = !!selected && profiles.some((p) => p.id === selected && p.id !== excludeProfile);
  const none = known ? "" : `<option value="" selected>Hedef seç</option>`;
  const local = profiles
    .filter((p) => p.id !== excludeProfile)
    .map((p) => `<option value="${esc(p.id)}" ${p.id === selected ? "selected" : ""}>${esc(profileTitle(p))}</option>`)
    .join("");
  // Senkrondaki açık cihazların kullanılabilir profilleri.
  const remote = (sync?.has_key ? sync.devices : [])
    .filter((d) => !d.this_device && d.online)
    .map((d) => `<optgroup label="${esc(d.name)}">${d.profiles.filter((p) => p.available && !isWeb(p.id.split(":")[0]))
      .map((p) => `<option value="dev:${esc(d.id)}|${esc(p.id)}" data-label="${esc(p.label)}">${esc(p.label)} · ${esc(d.name)}</option>`).join("")}</optgroup>`)
    .join("");
  return none + (remote ? `<optgroup label="Bu cihaz">${local}</optgroup>${remote}` : local);
}

/** Hedef seçilmeden devret düğmesi pasif. */
function bindTarget(sel: HTMLSelectElement | null, btn: HTMLButtonElement) {
  if (!sel) return;
  const upd = () => (btn.disabled = !sel.value || handoffBusy.has(btn.dataset.busy ?? ""));
  sel.addEventListener("change", upd);
  upd();
}

/** Süren devirler (oturum anahtarı): aynı oturum için ikinci tık yok sayılır. */
const handoffBusy = new Set<string>();

/** Devret düğmesi: tıklayınca kilitle, iş bitince aç. */
async function lockedHandoff(btn: HTMLButtonElement, sel: HTMLSelectElement, from: string, session: string, triggerKey?: string) {
  const k = `${from}|${session}`;
  if (!sel.value) return say("Önce hedef seç");
  if (handoffBusy.has(k)) return;
  handoffBusy.add(k);
  btn.disabled = true;
  try {
    await handoffTo(from, session, sel.value, sel.selectedOptions[0]?.dataset.label ?? sel.selectedOptions[0]?.text ?? "", triggerKey);
  } finally {
    handoffBusy.delete(k);
    btn.disabled = !sel.value;
  }
}

/** Hedef seçimine göre yerel ya da başka cihaza devir. */
async function handoffTo(from: string, session: string, target: string, label: string, triggerKey?: string) {
  if (!target.startsWith("dev:")) return handoff(from, session, target, triggerKey);
  const [dev, prof] = target.slice(4).split("|");
  say("Paket şifrelenip gönderiliyor…");
  try {
    await invoke("remote_send", { fromProfile: from, sessionId: session, toDevice: dev, toProfile: prof, toLabel: label });
    if (triggerKey) await invoke("dismiss_trigger", { key: triggerKey });
    say(`Gönderildi → ${label}. Hedef cihaz bir sonraki yenilemede açar.`);
  } catch (e) { say(`Gönderilemedi: ${e}`); }
}

function incomingHtml(): string {
  const name = (id: string) => sync?.devices.find((d) => d.id === id)?.name ?? "başka cihaz";
  return incoming.map((h, i) => `<div class="banner info">
    <b>Gelen devir</b> — ${esc(name(h.from_device_id))} · ${esc(PROVIDER_NAME[h.from_provider] ?? h.from_provider)}<br>
    <span class="muted">${esc(h.session_title ?? h.session_id.slice(0, 8))} → ${esc((() => { const p = profiles.find((x) => x.id === h.to_profile); return p ? profileTitle(p) : h.to_profile; })())}</span>
    <div class="acts"><button class="btn go" data-inacc="${i}">Başlat</button><button class="btn" data-inrej="${i}">Reddet</button></div>
  </div>`).join("");
}

function wireIncoming() {
  const go = async (i: number, accept: boolean) => {
    try {
      await invoke("incoming_respond", { id: incoming[i].id, accept });
      say(accept ? "Devir başlatıldı" : "Devir reddedildi");
    } catch (e) { say(String(e)); }
  };
  view.querySelectorAll<HTMLButtonElement>("[data-inacc]").forEach((b) => (b.onclick = () => go(Number(b.dataset.inacc), true)));
  view.querySelectorAll<HTMLButtonElement>("[data-inrej]").forEach((b) => (b.onclick = () => go(Number(b.dataset.inrej), false)));
}

/** Tercih sırasında kaynaktan farklı ilk aracın seçili profili. */
function preferredTarget(fromProvider: string): string | null {
  const prov = settings?.handoff_order.find((x) => x !== fromProvider);
  return prov ? settings?.default_profiles[prov] ?? `${prov}:default` : null;
}

function bannerHtml(): string {
  return triggers.map((t, i) => `<div class="banner">
    <b>${esc(t.from_label)}</b> ${esc(KIND_LABEL[t.window as WindowKind] ?? t.window)} kotası %${t.used_percent.toFixed(0)}.
    ${t.session_id ? `<br><span class="muted">Oturum: ${esc(t.session_title ?? t.session_id.slice(0, 8))}</span>` : `<br><span class="muted">Devredilecek aktif oturum yok.</span>`}
    ${t.session_id && !t.to_profile ? `<br><span class="muted">Eşiğin altında, verisi olan uygun hedef bulunamadı; elle seçebilirsin.</span>` : ""}
    <div class="acts">
      ${t.session_id ? `<select data-tsel="${i}">${targetOptions(t.from_profile, t.to_profile)}</select>
        <button class="btn go" data-tgo="${i}">Şimdi devret</button>` : ""}
      <button class="btn" data-tdis="${i}">Yoksay</button>
    </div></div>`).join("");
}

function wireBanners() {
  view.querySelectorAll<HTMLButtonElement>("[data-tgo]").forEach((b) => {
    const t = triggers[Number(b.dataset.tgo)];
    const sel = view.querySelector(`[data-tsel="${b.dataset.tgo}"]`) as HTMLSelectElement;
    b.dataset.busy = `${t.from_profile}|${t.session_id}`;
    bindTarget(sel, b);
    b.onclick = () => lockedHandoff(b, sel, t.from_profile, t.session_id!, t.key);
  });
  view.querySelectorAll<HTMLButtonElement>("[data-tdis]").forEach((b) => (b.onclick = () =>
    invoke("dismiss_trigger", { key: triggers[Number(b.dataset.tdis)].key })));
}

// ---- görünümler ----
/** Hesabı tek satırda: e-posta (yoksa not / kimlik) · plan */
function accountLine(a: AccountInfo | null | undefined): string {
  if (!a) return "";
  const who = a.email ?? a.note ?? (a.account_id ? `hesap ${a.account_id}` : "");
  return [who, a.plan].filter(Boolean).join(" · ");
}

function accountBlock(a: AccountInfo | null | undefined, profileId: string): string {
  const rows: [string, string | null][] = [
    ["E-posta", a?.email ?? null], ["Ad", a?.name ?? null], ["Plan", a?.plan ?? null], ["Organizasyon", a?.org ?? null],
    ["Giriş", a?.auth ?? null], ["Hesap kimliği", a?.email ? null : a?.account_id ?? null], ...(a?.details ?? []),
  ];
  const body = rows.filter(([, v]) => v).map(([k, v]) => `<div class="kv"><span>${esc(k)}</span><b>${esc(v!)}</b></div>`).join("");
  const noEmail = !a?.email;
  return `<div class="acct">${body || `<div class="muted" style="font-size:calc(12px*var(--fs))">Hesap bilgisi okunamadı.</div>`}
    <div class="kv"><span>Not</span><input class="note" data-note="${esc(profileId)}" value="${esc(a?.note ?? "")}"
      placeholder="${noEmail ? "e-posta ya da hatırlatıcı not" : "isteğe bağlı not"}"></div></div>`;
}

// ---- kart sırası ve sabitleme ----
let dragKey: string | null = null;
const PIN_SVG = `<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M5 2h6l-1 4 2.5 3h-9L6 6zM8 9v5" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round" stroke-linecap="round"/></svg>`;
const isPinned = (key: string) => !!settings?.pinned_cards.includes(key);

/** Sırayı / sabitleri kaydeder. Kartları Rust sıralar ve yeni "snapshot" yollar. */
async function saveLayout(visible: string[], pinned: string[]) {
  try {
    settings = await invoke<Settings>("set_card_layout", { visible, pinned });
  } catch (e) { return say(`Sıra kaydedilemedi: ${e}`); }
  if (tab === "usage") renderUsage();
}

function cardControls(key: string, keys: string[]): string {
  if (!isDesktop) return "";
  const i = keys.indexOf(key), pin = isPinned(key);
  // Sabitliler üstte durur: oklar yalnız kendi grubu içinde taşır.
  const can = (j: number) => j >= 0 && j < keys.length && isPinned(keys[j]) === pin;
  const btn = (act: string, label: string, title: string, off = false, cls = "") =>
    `<button class="${cls}" data-cardbtn="${act}" data-key="${esc(key)}" title="${title}" aria-label="${title}" ${off ? "disabled" : ""}>${label}</button>`;
  return `<span class="ctl">${btn("up", "▲", "Yukarı taşı", !can(i - 1))}${btn("down", "▼", "Aşağı taşı", !can(i + 1))}${btn("pin", PIN_SVG, pin ? "Sabitlemeyi kaldır" : "Sabitle", false, pin ? "pinned" : "")}</span>`;
}

function wireCards(keys: string[]) {
  if (!isDesktop) return;
  view.querySelectorAll<HTMLButtonElement>("[data-cardbtn]").forEach((b) => (b.onclick = () => {
    const key = b.dataset.key!, act = b.dataset.cardbtn!;
    const pinned = settings?.pinned_cards ?? [];
    if (act === "pin") return void saveLayout([], isPinned(key) ? pinned.filter((k) => k !== key) : [...pinned, key]);
    const next = [...keys];
    const i = next.indexOf(key), j = i + (act === "up" ? -1 : 1);
    [next[i], next[j]] = [next[j], next[i]];
    saveLayout(next, pinned);
  }));
  const cards = view.querySelectorAll<HTMLElement>("[data-card]");
  const unmark = () => cards.forEach((c) => c.classList.remove("drop-before", "drop-after"));
  const after = (c: HTMLElement, y: number) => { const r = c.getBoundingClientRect(); return y > r.top + r.height / 2; };
  cards.forEach((c) => {
    const key = c.dataset.card!;
    const accepts = () => dragKey !== null && dragKey !== key && isPinned(dragKey) === isPinned(key);
    c.ondragstart = (e) => {
      dragKey = key;
      e.dataTransfer!.setData("text/plain", key);
      e.dataTransfer!.effectAllowed = "move";
    };
    c.ondragover = (e) => {
      if (!accepts()) return;
      e.preventDefault();
      unmark();
      c.classList.add(after(c, e.clientY) ? "drop-after" : "drop-before");
    };
    c.ondrop = (e) => {
      if (!accepts()) return;
      e.preventDefault();
      const moved = dragKey!;
      const next = keys.filter((k) => k !== moved);
      next.splice(next.indexOf(key) + (after(c, e.clientY) ? 1 : 0), 0, moved);
      dragKey = null;
      saveLayout(next, settings?.pinned_cards ?? []);
    };
    c.ondragend = () => { dragKey = null; renderUsage(); };
  });
}

function renderUsage() {
  if (!snap) return (view.innerHTML = `<p class="muted">Yükleniyor…</p>`);
  // Sürüklerken yeniden çizme (sürüklenen kart yok olur).
  if (dragKey) return;
  const focused = (document.activeElement as HTMLElement | null)?.dataset;
  const visible = snap.providers.filter((p) => p.installed || p.windows.length);
  const keys = visible.map((p) => p.profile_id);
  const cards = visible.map((p) => {
    const hot = p.windows.some((w) => (w.used_percent ?? 0) >= threshold());
    const accounts = [...new Set(p.windows.map((w) => w.account ?? ""))];
    const wins = p.windows.map((w) => {
      const pct = w.used_percent;
      const cls = pct == null ? "" : pct >= threshold() ? "bad" : pct >= 70 ? "warn" : "";
      const right = pct != null ? `${pct.toFixed(0)}%` : w.tokens_used != null ? `${fmtTok(w.tokens_used)} tok` : "–";
      const acc = accounts.length > 1 ? ` · ${esc((w.account ?? "").slice(0, 10))}` : "";
      const est = w.source.endsWith("estimate") ? `<span title="Kesin yüzde için Claude Code statusline kancası gerekir">tahmini</span>` : "";
      return `<div class="win">
        <div class="row"><span>${KIND_LABEL[w.kind]}${acc}</span><b>${right}</b></div>
        ${w.label ? `<div class="lbl" title="${esc(w.label)}">${esc(w.label)}</div>` : ""}
        <div class="bar ${pct == null ? "unknown" : ""}"><i class="${cls}" style="width:${Math.min(pct ?? 0, 100)}%"></i></div>
        <div class="sub"><span>${w.resets_at ? `sıfırlanma: ${countdown(w.resets_at)}` : ""}</span>${est}</div>
      </div>`;
    }).join("");
    const active = p.sessions.filter((s) => s.active).length;
    return `<div class="card ${hot ? "alert" : ""}" data-card="${esc(p.profile_id)}" draggable="${isDesktop && keys.length > 1}">
      <h3 class="ch"><span>${esc(statusTitle(p))}${hot ? `<span class="badge">limit yakın</span>` : ""}</span>
      <small>${active} aktif oturum</small>${cardControls(p.profile_id, keys)}</h3>
      ${accountLine(p.account) ? `<div class="who" title="${esc([p.account?.org, p.account?.auth].filter(Boolean).join(" · "))}">${esc(accountLine(p.account))}</div>` : ""}
      ${wins || (p.installed ? "" : `<p class="muted">Henüz giriş yapılmadı — Hesaplar'dan açın.</p>`)}
      ${p.error ? `<p class="muted">⚠ ${esc(p.error)}</p>` : ""}
    </div>`;
  });
  view.innerHTML = incomingHtml() + bannerHtml() + (cards.join("") || `<p class="muted">Desteklenen araç bulunamadı.</p>`);
  wireBanners();
  wireIncoming();
  wireCards(keys);
  if (focused?.cardbtn && focused.key) {
    const sel = `[data-key="${CSS.escape(focused.key)}"]`;
    // Basılan ok artık pasifse (kart uca geldi) aynı karttaki başka düğmeye geç.
    (view.querySelector<HTMLButtonElement>(`[data-cardbtn="${focused.cardbtn}"]${sel}:not(:disabled)`)
      ?? view.querySelector<HTMLButtonElement>(`[data-cardbtn]${sel}:not(:disabled)`))?.focus();
  }
}

/** Öneri kartındaki sohbeti Sohbet sekmesinde tek başına göster. */
function showSession(id: string) {
  chatQuery = id;
  chatFilter = "all";
  document.querySelector<HTMLButtonElement>('nav button[data-tab="sessions"]')!.click();
}

function renderAdvice() {
  if (advice === null) return void (view.innerHTML = `<p class="muted">Öneriler hesaplanıyor…</p>`);
  const hidden = new Set(hiddenAdvice());
  const items = advice.filter((a) => !hidden.has(a.id));
  const hiddenCount = advice.length - items.length;
  const session = (a: Advice) => snap?.providers.find((p) => p.profile_id === a.session_ref?.profile_id)?.sessions.find((s) => s.id === a.session_ref?.id);
  view.innerHTML = bannerHtml() + (items.map((a, i) => {
    const ref = a.session_ref;
    return `<div class="card adv ${a.severity}">
      <h3><span>${a.severity === "warn" ? "⚠" : "ℹ"} ${esc(a.title)}</span></h3>
      <div class="d">${esc(a.detail)}</div>
      <div class="acts">
        ${ref ? `<button class="btn sm" data-ashow="${i}">Sohbeti göster</button>` : ""}
        ${ref && a.action === "new_chat" ? `<button class="btn sm go" data-anew="${i}" title="Aynı klasörde, aynı hesapla yeni terminal açar">Yeni sohbet aç</button>` : ""}
        ${ref && a.action === "handoff" ? `<select data-ato="${i}">${targetOptions(ref.profile_id, preferredTarget(ref.provider))}</select>
          <button class="btn sm go" data-aho="${i}">Devret</button>` : ""}
        <button class="btn sm" data-ahide="${i}">Gizle</button>
      </div></div>`;
  }).join("") || (triggers.length ? "" : `<p class="muted">Şu an öneri yok.</p>`))
    + (hiddenCount ? `<button class="btn sm" id="a-unhide">Gizlenenleri göster (${hiddenCount})</button>` : "");

  const on = (attr: string, fn: (a: Advice, i: string) => void) =>
    view.querySelectorAll<HTMLButtonElement>(`[data-${attr}]`).forEach((b) => (b.onclick = () => {
      const i = b.getAttribute(`data-${attr}`)!;
      fn(items[Number(i)], i);
    }));
  wireBanners();
  on("ashow", (a) => showSession(a.session_ref!.id));
  on("anew", async (a) => {
    try {
      await invoke("launch_profile", { id: a.session_ref!.profile_id, cwd: session(a)?.cwd ?? null });
      say("Yeni sohbet açıldı");
    } catch (e) { say(String(e)); }
  });
  view.querySelectorAll<HTMLButtonElement>("[data-aho]").forEach((b) => {
    const a = items[Number(b.dataset.aho)];
    const sel = view.querySelector(`select[data-ato="${b.dataset.aho}"]`) as HTMLSelectElement;
    b.dataset.busy = `${a.session_ref!.profile_id}|${a.session_ref!.id}`;
    bindTarget(sel, b);
    b.onclick = () => lockedHandoff(b, sel, a.session_ref!.profile_id, a.session_ref!.id);
  });
  on("ahide", (a) => {
    localStorage.setItem(HIDDEN_KEY, JSON.stringify([...hiddenAdvice(), a.id].slice(-200)));
    updateAdviceBadge();
    renderAdvice();
  });
  const un = document.getElementById("a-unhide");
  if (un) un.onclick = () => { localStorage.removeItem(HIDDEN_KEY); updateAdviceBadge(); renderAdvice(); };
}

/** "Öneri" sekmesindeki sayaç: gizlenmemiş öneriler; aralarında uyarı varsa uyarı rengi. */
function updateAdviceBadge() {
  const hidden = new Set(hiddenAdvice());
  const items = (advice ?? []).filter((a) => !hidden.has(a.id));
  const warn = triggers.length > 0 || items.some((a) => a.severity === "warn");
  const n = items.length + triggers.length;
  document.querySelector('nav button[data-tab="advice"]')!.innerHTML =
    "Öneri" + (n ? `<span class="cnt ${warn ? "warn" : ""}">${n}</span>` : "");
}

let adviceAt = 0;
async function loadAdvice() {
  adviceAt = Date.now();
  try {
    advice = await invoke<Advice[]>("get_advice");
  } catch (e) { return say(`Öneriler alınamadı: ${e}`); }
  updateAdviceBadge();
  // Hedef seçimi açıkken yeniden çizme.
  if (tab === "advice" && !(document.activeElement instanceof HTMLSelectElement)) renderAdvice();
}

/** Sohbetler: tüm cihazlardaki sohbetler; aç, yaz (mesaj gönder), devret. */
interface ChatItem {
  key: string; device: RemoteDevice | null; provider: string; profile: string; id: string;
  title: string | null; cwd: string | null; origin: string | null; active: boolean; last: string | null;
}

function chatItems(): ChatItem[] {
  const out: ChatItem[] = [];
  for (const p of snap?.providers ?? []) {
    for (const x of p.sessions) {
      out.push({ key: `local|${x.id}`, device: null, provider: p.id, profile: p.profile_id, id: x.id, title: x.title,
        cwd: x.cwd, origin: x.origin, active: x.active, last: x.last_activity ?? x.started_at });
    }
  }
  for (const d of sync?.devices ?? []) {
    if (d.this_device) continue;
    for (const x of d.sessions) {
      out.push({ key: `${d.id}|${x.session_id}`, device: d, provider: x.provider, profile: x.profile, id: x.session_id, title: x.title,
        cwd: x.cwd, origin: x.origin, active: x.active && d.online, last: x.last_activity });
    }
  }
  return out;
}

function chatLog(it: ChatItem): string {
  const entries = chats.filter((c) => c.session_id === it.id && (c.device_id ?? null) === (it.device?.id ?? null));
  return entries.slice(-6).map((c) => `<div class="msg">
    ${c.text ? `<div class="me">› ${esc(c.text)}</div>` : `<div class="me muted">› ${c.kind === "open" ? "aç" : c.kind}</div>`}
    ${c.pending ? `<div class="muted">yanıt bekleniyor…</div>` :
      c.ok ? `<pre class="out">${esc(c.output ?? "")}</pre>` : `<div class="err">⚠ ${esc(c.error ?? "başarısız")}</div>`}
  </div>`).join("");
}

function renderChats() {
  if (!snap) return;
  // Yazarken yeniden çizip metni bozma.
  if (document.activeElement instanceof HTMLTextAreaElement && view.contains(document.activeElement)) return;
  const q = chatQuery.toLowerCase();
  const items = chatItems()
    .filter((i) => chatFilter === "all" || i.active)
    .filter((i) => !q || `${i.title ?? ""} ${i.cwd ?? ""} ${PROVIDER_NAME[i.provider] ?? i.provider} ${i.device?.name ?? ""} ${i.id}`.toLowerCase().includes(q))
    .sort((a, b) => Number(b.active) - Number(a.active) || (b.last ?? "").localeCompare(a.last ?? ""));
  const groups = new Map<string, ChatItem[]>();
  for (const i of items) {
    const g = i.device ? i.device.id : "local";
    groups.set(g, [...(groups.get(g) ?? []), i]);
  }
  const canRemote = !!sync?.has_key;
  const row = (it: ChatItem) => {
    const k = esc(it.key);
    const remote = !!it.device;
    const web = isWeb(it.provider);
    const sendable = it.provider !== "gemini_web" || true;
    const offline = remote && !it.device!.online;
    return `<div class="sess chat"><span class="dot ${it.active ? "on" : ""}"></span><div>
      <div class="t">${esc(it.title ?? it.id.slice(0, 8))}</div>
      <div class="m">${esc(PROVIDER_NAME[it.provider] ?? it.provider)}${it.origin && !web ? ` · ${esc(it.origin)}` : ""} · ${ago(it.last)}</div>
      ${it.cwd ? `<div class="p" title="${esc(it.cwd)}"><bdi>${esc(it.cwd)}</bdi></div>` : ""}
      <div class="acts">
        <button class="btn sm" data-copen="${k}" ${offline || (remote && !canRemote) ? "disabled" : ""}
          title="${remote ? "Sohbeti o cihazda açar" : web ? "Sohbeti tarayıcıda açar" : "Sohbete yeni terminalde devam eder"}">Aç${remote ? " (orada)" : ""}</button>
        ${sendable ? `<button class="btn sm" data-cwrite="${k}" ${offline || (remote && !canRemote) ? "disabled" : ""}>Yaz</button>` : ""}
        ${remote ? "" : `<select data-to="${esc(it.profile)}|${esc(it.id)}">${targetOptions(it.profile, preferredTarget(it.provider))}</select>
          <button class="btn sm" data-ho="${esc(it.profile)}|${esc(it.id)}">Devret</button>`}
      </div>
      ${composerOpen.has(it.key) ? `<div class="composer">
        <textarea data-cdraft="${k}" rows="3" placeholder="${web ? "Mesaj tarayıcıdaki sohbete yazılıp gönderilir" : "Mesaj; araç bu sohbette bir tur çalışıp yanıtı buraya getirir"}">${esc(drafts.get(it.key) ?? "")}</textarea>
        <div class="acts">
          ${web ? "" : `<label class="chk"><input type="checkbox" data-cedit="${k}"> Dosya değişikliğine izin ver</label>`}
          <button class="btn go sm" data-csend="${k}">Gönder</button>
        </div>
        ${it.active && !remote && !web ? `<div class="muted" style="font-size:calc(11px*var(--fs))">Bu sohbet şu an başka bir pencerede açık görünüyor; aynı anda iki yerden yazmak karışıklığa yol açabilir.</div>` : ""}
      </div>` : ""}
      ${chatLog(it)}
    </div></div>`;
  };
  const head = `<div class="chatbar"><input id="c-q" placeholder="Sohbet ara…" value="${esc(chatQuery)}">
    <select id="c-f"><option value="all">Tümü</option><option value="active">Aktif</option></select></div>`;
  const note = !canRemote && (sync?.devices.length ?? 0) > 1
    ? `<p class="muted" style="font-size:calc(11px*var(--fs))">Diğer cihazlardaki sohbetlere yazmak için Cihaz sekmesinde şifreleme parolasını girin.</p>` : "";
  view.innerHTML = head + note + ([...groups.entries()].map(([g, list]) => {
    const d = list[0].device;
    return `<div class="card"><h3><span>${d ? `<span class="dot ${d.online ? "on" : ""}"></span>${esc(d.name)}` : `Bu cihaz`}</span>
      <small>${list.length} sohbet${d && !d.online ? ` · ${ago(d.last_seen)}` : ""}</small></h3>
      ${list.slice(0, 40).map(row).join("")}</div>`;
  }).join("") || `<p class="muted">Sohbet bulunamadı.</p>`);

  const find = (k: string) => chatItems().find((i) => i.key === k)!;
  const qEl = document.getElementById("c-q") as HTMLInputElement;
  qEl.oninput = () => { chatQuery = qEl.value; const pos = qEl.selectionStart; renderChats(); const n = document.getElementById("c-q") as HTMLInputElement; n.focus(); n.setSelectionRange(pos, pos); };
  const fEl = document.getElementById("c-f") as HTMLSelectElement;
  fEl.value = chatFilter;
  fEl.onchange = () => { chatFilter = fEl.value as "all" | "active"; renderChats(); };
  const remoteSession = (it: ChatItem): RemoteSession => it.device!.sessions.find((x) => x.session_id === it.id)!;
  view.querySelectorAll<HTMLButtonElement>("[data-copen]").forEach((b) => (b.onclick = async () => {
    const it = find(b.dataset.copen!);
    try {
      if (it.device) {
        await invoke("chat_remote", { device: it.device.id, session: remoteSession(it), kind: "open", text: null, allowEdits: false });
        say(`${it.device.name} cihazına "aç" komutu gönderildi`);
      } else {
        await invoke("chat_open", { profileId: it.profile, sessionId: it.id, cwd: it.cwd });
        say(isWeb(it.provider) ? "Tarayıcıda açıldı" : "Terminal açıldı");
      }
    } catch (e) { say(String(e)); }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-cwrite]").forEach((b) => (b.onclick = () => {
    const k = b.dataset.cwrite!;
    composerOpen.has(k) ? composerOpen.delete(k) : composerOpen.add(k);
    renderChats();
    (view.querySelector(`textarea[data-cdraft="${CSS.escape(k)}"]`) as HTMLTextAreaElement | null)?.focus();
  }));
  view.querySelectorAll<HTMLTextAreaElement>("textarea[data-cdraft]").forEach((t) => {
    t.oninput = () => drafts.set(t.dataset.cdraft!, t.value);
    t.onblur = () => setTimeout(() => { if (!(document.activeElement instanceof HTMLTextAreaElement)) renderChats(); }, 300);
  });
  view.querySelectorAll<HTMLButtonElement>("[data-csend]").forEach((b) => (b.onclick = async () => {
    const k = b.dataset.csend!;
    const it = find(k);
    const text = (drafts.get(k) ?? "").trim();
    if (!text) return say("Mesaj boş");
    const allowEdits = (view.querySelector(`input[data-cedit="${CSS.escape(k)}"]`) as HTMLInputElement | null)?.checked ?? false;
    try {
      if (it.device) await invoke("chat_remote", { device: it.device.id, session: remoteSession(it), kind: "message", text, allowEdits });
      else await invoke("chat_send", { profileId: it.profile, sessionId: it.id, cwd: it.cwd, text, allowEdits });
      drafts.delete(k);
      (document.activeElement as HTMLElement | null)?.blur();
      chats = await invoke<ChatEntry[]>("chat_results");
      say("Gönderildi; yanıt gelince burada görünür");
      renderChats();
    } catch (e) { say(String(e)); }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-ho]").forEach((b) => {
    const [from, sid] = b.dataset.ho!.split("|");
    const sel = view.querySelector(`select[data-to="${CSS.escape(b.dataset.ho!)}"]`) as HTMLSelectElement;
    b.dataset.busy = `${from}|${sid}`;
    bindTarget(sel, b);
    b.onclick = () => lockedHandoff(b, sel, from, sid);
  });
}

type DesktopApp = { id: string; name: string; provider: string; installed: boolean; supported: boolean; note: string; opened_profiles: string[] };
type DesktopSwitch = { app: string; profile_id: string; data_dir: string | null; first_login: boolean; message: string };

/** Profilin masaüstü uygulaması düğmesi (uygulama kuruluysa). */
function desktopButton(apps: DesktopApp[], p: Profile): string {
  const a = apps.find((x) => x.provider === p.provider && x.installed);
  if (!a) return "";
  if (!a.supported) return `<span class="muted" style="font-size:calc(10px*var(--fs))" title="${esc(a.note)}">masaüstü: desteklenmiyor</span>`;
  const first = !!p.home && !a.opened_profiles.includes(p.id);
  const tip = `${a.name} kapatılıp bu hesapla yeniden açılır` + (first ? ". İlk kullanım: açılınca bu hesapla bir kez giriş yapın." : "");
  return `<button class="btn sm" data-desk="${esc(p.id)}" data-deskname="${esc(a.name)}" data-first="${first ? 1 : ""}" title="${esc(tip)}">Buna geç (masaüstü)</button>`;
}

async function renderAccounts() {
  profiles = await invoke<Profile[]>("list_profiles");
  const deskApps = await invoke<DesktopApp[]>("desktop_apps").catch(() => [] as DesktopApp[]);
  const byProv = new Map<string, Profile[]>();
  profiles.forEach((p) => byProv.set(p.provider, [...(byProv.get(p.provider) ?? []), p]));
  const defaults = settings?.default_profiles ?? {};
  const usage = (id: string) => {
    const st = snap?.providers.find((p) => p.profile_id === id);
    const top = st?.windows.reduce<number | null>((m, w) => (w.used_percent != null && (m == null || w.used_percent > m) ? w.used_percent : m), null);
    return top != null ? `%${top.toFixed(0)}` : st?.installed ? "" : "giriş yok";
  };
  view.innerHTML = `<button class="primary" id="np-open" style="width:100%;margin-bottom:8px">+ Yeni hesap</button>` +
    [...byProv.entries()].map(([prov, list]) => `
    <div class="card"><h3><span>${esc(PROVIDER_NAME[prov] ?? prov)}</span></h3>
    ${list.map((p) => {
      const isDef = defaults[prov] ? defaults[prov] === p.id : !p.home;
      const st = snap?.providers.find((x) => x.profile_id === p.id);
      return `<div class="prof">
        <span class="star" title="Devirde bu araç için kullanılacak hesap">${isDef ? "★" : "☆"}</span>
        <span class="n" title="${esc(p.home ?? "aracın varsayılan dizini")}">${esc(p.home ? p.name : "varsayılan")}
          <small class="muted">${esc(accountLine(st?.account))}</small></span>
        <span class="muted">${usage(p.id)}</span>
        ${prov === "antigravity" ? "" : `<button class="btn sm" data-open="${esc(p.id)}" title="Bu hesapla yeni terminalde aç">Aç</button>`}
        ${desktopButton(deskApps, p)}
        ${isDef ? "" : `<button class="btn sm" data-def="${esc(p.id)}">★</button>`}
        ${p.home ? `<button class="btn sm" data-rm="${esc(p.id)}" title="Listeden kaldır">✕</button>` : ""}
        <button class="btn sm" data-info="${esc(p.id)}" title="Hesap ayrıntıları">ⓘ</button>
      </div>
      <div class="acct-wrap" data-infobox="${esc(p.id)}" hidden>${accountBlock(st?.account, p.id)}</div>`;
    }).join("")}</div>`).join("") + `
    <div class="card" id="np-card"><h3>Hesap ekle</h3>
      <div class="row2">
        <select id="np-prov">${["claude_code", "codex", "gemini", "opencode"].map((p) => `<option value="${p}">${PROVIDER_NAME[p]}</option>`).join("")}</select>
        <input id="np-name" placeholder="ad (ör. is, kisisel)">
      </div>
      <p class="muted" style="font-size:calc(11px*var(--fs))">Her hesap ayrı bir ayar klasöründe tutulur. Ekledikten sonra “Aç” ile terminalde aracı başlatıp o hesapla giriş yapın.</p>
      <button class="primary" id="np-add">Ekle</button>
    </div>`;

  view.querySelectorAll<HTMLButtonElement>("[data-info]").forEach((b) => (b.onclick = () => {
    const box = view.querySelector<HTMLElement>(`[data-infobox="${CSS.escape(b.dataset.info!)}"]`)!;
    box.hidden = !box.hidden;
  }));
  view.querySelectorAll<HTMLInputElement>("input[data-note]").forEach((i) => (i.onchange = async () => {
    try { await invoke("set_account_note", { id: i.dataset.note, note: i.value }); say("Not kaydedildi"); invoke("refresh"); }
    catch (e) { say(String(e)); }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-open]").forEach((b) => (b.onclick = async () => {
    try { await invoke("launch_profile", { id: b.dataset.open, cwd: null }); say("Terminal açıldı"); } catch (e) { say(String(e)); }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-desk]").forEach((b) => (b.onclick = async () => {
    const name = b.dataset.deskname ?? "Uygulama";
    const first = b.dataset.first ? `\n\nBu hesapla ilk açılış: ${name} boş bir oturumla açılacak, bu hesapla bir kez giriş yapın. Sonraki geçişlerde oturum hazır olur.` : "";
    if (!(await ask(`${name} kapatılıp bu hesapla yeniden açılsın mı? Açık pencereleri kapanır.${first}`))) return;
    b.disabled = true;
    say(`${name} kapatılıyor…`);
    try {
      const r = await invoke<DesktopSwitch>("desktop_switch", { profileId: b.dataset.desk });
      say(r.message);
      renderAccounts();
    } catch (e) { say(String(e)); b.disabled = false; }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-def]").forEach((b) => (b.onclick = async () => {
    await invoke("set_default_profile", { id: b.dataset.def });
    settings = await invoke<Settings>("get_settings");
    renderAccounts();
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-rm]").forEach((b) => (b.onclick = async () => {
    if (!(await ask("Profil listeden kaldırılsın mı? (Klasörü ve giriş bilgileri diskte kalır.)"))) return;
    const dir = await invoke<string | null>("remove_profile", { id: b.dataset.rm });
    say(dir ? `Kaldırıldı. Klasör duruyor: ${dir}` : "Kaldırıldı");
    renderAccounts();
  }));
  document.getElementById("np-open")!.onclick = () => {
    const card = document.getElementById("np-card")!;
    card.scrollIntoView({ behavior: "smooth", block: "center" });
    card.classList.add("flash");
    setTimeout(() => card.classList.remove("flash"), 1200);
    (document.getElementById("np-name") as HTMLInputElement).focus();
  };
  document.getElementById("np-add")!.onclick = async () => {
    const provider = (document.getElementById("np-prov") as HTMLSelectElement).value;
    const name = (document.getElementById("np-name") as HTMLInputElement).value;
    try {
      await invoke("add_profile", { provider, name });
      say("Hesap eklendi; “Aç” ile giriş yapın");
      renderAccounts();
      invoke("refresh");
    } catch (e) { say(String(e)); }
  };
}

const OS_NAME: Record<string, string> = { macos: "macOS", windows: "Windows", linux: "Linux" };

function remoteWindowRow(w: RemoteWindow): string {
  const pct = w.used_percent;
  const prof = w.profile.endsWith(":default") ? "" : ` · ${w.profile.split(":")[1]}`;
  const kind = KIND_LABEL[w.kind as WindowKind] ?? w.kind;
  const name = `${PROVIDER_NAME[w.provider] ?? w.provider}${prof} ${kind.toLowerCase()}${w.label ? ` (${w.label.split(",")[0]}…)` : ""}`;
  const cls = pct == null ? "" : pct >= threshold() ? "bad" : pct >= 70 ? "warn" : "";
  return `<div class="mini"><span class="k" title="${esc(w.label ?? "")}">${esc(name)}</span>
    <span class="bar ${pct == null ? "unknown" : ""}"><i class="${cls}" style="width:${Math.min(pct ?? 0, 100)}%"></i></span>
    <b>${pct != null ? `${pct.toFixed(0)}%` : w.tokens_used != null ? fmtTok(w.tokens_used) : "–"}</b></div>`;
}

let cfgBackend: Backend = "supabase";

/** Seçili arka ucun alanları (Cihaz sekmesi ve kurulum sihirbazı). */
function syncFieldsHtml(c: SyncSettings): string {
  const m = c.mssql;
  const saved = (v: string | undefined, fallback: string) => (v ? "kayıtlı — değiştirmek için yazın" : fallback);
  const workspaceField = `<label class="f"><span>Çalışma alanı adı (tüm cihazlarınızda aynı)</span><input id="sy-ws" placeholder="ör. ofis" value="${esc(c.workspace)}"></label>`;
  return c.backend === "supabase" ? `
      <label class="f"><span>Supabase proje adresi</span><input id="sy-url" placeholder="https://xxxx.supabase.co" value="${esc(c.supabase_url)}"></label>
      <label class="f"><span>Publishable / anon anahtar</span><input id="sy-key" placeholder="${saved(c.supabase_anon_key, "sb_publishable_… veya eyJ…")}"></label>
      <p class="muted" style="font-size:calc(11px*var(--fs))">Kurulum: docs/SUPABASE.md</p>` : c.backend === "mssql" ? `
      <label class="f"><span>Sunucu</span><input id="sy-ms-server" placeholder="192.168.1.20" value="${esc(m?.server ?? "")}"></label>
      <label class="f"><span>Port</span><input id="sy-ms-port" type="number" min="1" max="65535" placeholder="1433" value="${m?.port || ""}"></label>
      <label class="f"><span>Veritabanı</span><input id="sy-ms-db" placeholder="takip" value="${esc(m?.database ?? "")}"></label>
      <label class="f"><span>Kullanıcı</span><input id="sy-ms-user" placeholder="takip" value="${esc(m?.user ?? "")}"></label>
      <label class="f"><span>Parola</span><input id="sy-ms-pass" type="password" autocomplete="off" placeholder="${saved(m?.password, "")}"></label>
      <label class="f"><span>ya da bağlantı dizesi (doluysa üstteki alanlar kullanılmaz)</span><input id="sy-ms-cs" type="password" autocomplete="off" placeholder="${saved(m?.connection_string, "Server=tcp:sunucu,1433;Database=takip;User Id=…;Password=…")}"></label>
      <label style="display:block;font-size:calc(12px*var(--fs));margin:6px 0"><input id="sy-ms-trust" type="checkbox" ${m?.trust_server_certificate ? "checked" : ""}> Sunucu sertifikasına güven (TrustServerCertificate)</label>
      ${workspaceField}
      <p class="muted" style="font-size:calc(11px*var(--fs))">Kurulum: docs/SELF_HOSTED.md (SQL Server bölümü). Veritabanı parolasını bilen herkes kayıtları görebilir (sohbet içerikleri hariç).</p>` : c.backend === "mongo" ? `
      <label class="f"><span>Bağlantı URI'si</span><input id="sy-mg-uri" type="password" autocomplete="off" placeholder="${saved(c.mongo?.uri, "mongodb+srv://takip:parola@küme.mongodb.net")}"></label>
      <label class="f"><span>Veritabanı adı</span><input id="sy-mg-db" placeholder="takip" value="${esc(c.mongo?.database ?? "")}"></label>
      ${workspaceField}
      <p class="muted" style="font-size:calc(11px*var(--fs))">MongoDB Atlas (mongodb+srv://…) ya da kendi sunucunuz (mongodb://…). Kurulum: docs/SELF_HOSTED.md (MongoDB bölümü). Veritabanı parolasını bilen herkes kayıtları görebilir (sohbet içerikleri hariç).</p>` : `
      <label class="f"><span>Bağlantı adresi</span><input id="sy-pg" placeholder="${saved(c.postgres_url, "postgres://takip:parola@192.168.1.20:5432/takip")}"></label>
      ${workspaceField}
      <p class="muted" style="font-size:calc(11px*var(--fs))">Şirket ağındaki bir bilgisayarda Docker ile: server/postgres (docker compose up -d).
      Bağlantı yerel ağda şifresiz gider; veritabanı parolasını bilen herkes kayıtları görebilir (sohbet içerikleri hariç).</p>`;
}

const emptySync = (backend: Backend): SyncSettings => ({ backend, supabase_url: "", supabase_anon_key: "", postgres_url: "", workspace: "" });

/** Formdaki (kaydedilmemiş) değerler. Boş bırakılan gizli alan, hedef aynıysa kayıtlı değeri korur. */
function readSyncForm(root: HTMLElement, backend: Backend, base: SyncSettings | null): SyncSettings {
  const el = (id: string) => root.querySelector<HTMLInputElement>(`#${id}`);
  const v = (id: string) => el(id)?.value.trim() ?? "";
  const prev = base ?? emptySync(backend);
  const pm = prev.mssql;
  let mssql = pm;
  if (backend === "mssql") {
    const server = v("sy-ms-server"), database = v("sy-ms-db"), user = v("sy-ms-user");
    const sameLogin = server === pm?.server && user === pm?.user;
    mssql = {
      server, database, user,
      port: Number(v("sy-ms-port")) || 0,
      password: el("sy-ms-pass")!.value || (sameLogin ? pm?.password ?? "" : ""),
      connection_string: v("sy-ms-cs") || (sameLogin && database === pm?.database ? pm?.connection_string ?? "" : ""),
      trust_server_certificate: el("sy-ms-trust")!.checked,
    };
  }
  const supabase = backend === "supabase";
  return {
    backend,
    supabase_url: supabase ? v("sy-url") : prev.supabase_url,
    supabase_anon_key: supabase ? v("sy-key") || (v("sy-url") === prev.supabase_url ? prev.supabase_anon_key : "") : prev.supabase_anon_key,
    postgres_url: backend === "postgres" ? v("sy-pg") || prev.postgres_url : prev.postgres_url,
    workspace: supabase ? prev.workspace : v("sy-ws"),
    mssql,
    mongo: backend === "mongo" ? { uri: v("sy-mg-uri") || prev.mongo?.uri || "", database: v("sy-mg-db") } : prev.mongo,
  };
}

function syncToolsHtml(backend: Backend): string {
  return `<div class="tools"><button class="btn" id="sy-test">Bağlantıyı dene</button>
    ${backend === "supabase" ? "" : `<button class="btn" id="sy-schema">Şemayı kur</button>`}</div>
    <p id="sy-result" class="result" role="status" hidden></p>
    ${backend === "supabase" ? `<p class="muted" style="font-size:calc(11px*var(--fs))">Tablolar widget'tan kurulmaz: Supabase → SQL Editor'de
    <code>supabase/migrations</code> altındaki 0001, 0002 ve 0003 dosyalarını sırayla yapıştırıp çalıştırın (ya da <code>supabase db push</code>).</p>` : ""}`;
}

function wireSyncTools(root: HTMLElement, read: () => SyncSettings) {
  const out = root.querySelector<HTMLElement>("#sy-result")!;
  const buttons = () => root.querySelectorAll<HTMLButtonElement>("#sy-test, #sy-schema");
  const run = async (cmd: "sync_test" | "sync_install_schema", cfg: SyncSettings, busy: string) => {
    out.hidden = false;
    out.className = "result";
    out.textContent = busy;
    buttons().forEach((b) => (b.disabled = true));
    try {
      const r = await invoke<SyncCheck>(cmd, { cfg });
      out.className = `result ${r.ok ? "ok" : "bad"}`;
      out.textContent = r.message;
    } catch (e) {
      out.className = "result bad";
      out.textContent = String(e);
    }
    buttons().forEach((b) => (b.disabled = false));
    out.scrollIntoView({ block: "nearest" });
  };
  root.querySelector<HTMLButtonElement>("#sy-test")!.onclick = () => run("sync_test", read(), "Deneniyor…");
  const schema = root.querySelector<HTMLButtonElement>("#sy-schema");
  if (schema) schema.onclick = async () => {
    const cfg = read();
    const where = cfg.backend === "postgres" ? "Postgres" : cfg.backend === "mongo" ? "MongoDB" : "SQL Server";
    const what = cfg.backend === "mongo" ? "koleksiyonları ve indeksleri" : "tabloları";
    if (!(await ask(`Formdaki ${where} veritabanında eksik Takip ${what} oluşturulsun mu? (Var olan kayıtlar değişmez.)`))) return;
    run("sync_install_schema", cfg, "Şema kuruluyor…");
  };
}

function syncConfigHtml(cur: SyncSettings | null): string {
  const c = cur ?? emptySync(cfgBackend);
  cfgBackend = c.backend;
  return `<div class="card"><h3>Cihazlar arası senkron</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Diğer bilgisayarlarınızdaki sohbetleri ve kotaları görmek için ortak bir veritabanı bağlayın.
    Giriş bilgileri gitmez; sohbet içerikleri (devir, mesajlar) uçtan uca şifreli gider.</p>
    <div class="seg wrap"><button data-be="supabase" class="${c.backend === "supabase" ? "on" : ""}">Supabase (bulut)</button>
      <button data-be="postgres" class="${c.backend === "postgres" ? "on" : ""}">Kendi Postgres sunucum</button>
      <button data-be="mssql" class="${c.backend === "mssql" ? "on" : ""}">SQL Server</button>
      <button data-be="mongo" class="${c.backend === "mongo" ? "on" : ""}">MongoDB</button></div>
    ${syncFieldsHtml(c)}
    ${syncToolsHtml(c.backend)}
    <button class="primary" id="sy-save">Bağla</button>
    ${cur ? `<button class="btn" id="sy-cancel" style="margin-left:6px">Vazgeç</button>` : ""}</div>`;
}

function wireSyncConfig() {
  view.querySelectorAll<HTMLButtonElement>("[data-be]").forEach((b) => (b.onclick = () => {
    cfgBackend = b.dataset.be as Backend;
    view.innerHTML = syncConfigHtml({ ...(settings?.sync ?? emptySync(cfgBackend)), backend: cfgBackend });
    wireSyncConfig();
  }));
  const cancel = document.getElementById("sy-cancel");
  if (cancel) cancel.onclick = () => { editingSync = false; renderDevices(); };
  const read = () => readSyncForm(view, cfgBackend, settings?.sync ?? null);
  wireSyncTools(view, read);
  document.getElementById("sy-save")!.onclick = async () => {
    const cfg = read();
    say("Bağlantı deneniyor…");
    try {
      await invoke("sync_configure", { cfg });
      settings = await invoke<Settings>("get_settings");
      sync = await invoke<SyncStatus>("sync_status");
      editingSync = false;
      say("Bağlandı");
      renderDevices();
    } catch (e) { say(String(e)); }
  };
}

let editingSync = false;

function renderDevices() {
  const st = sync;
  if (editingSync && isDesktop) {
    view.innerHTML = syncConfigHtml(settings?.sync ?? null);
    wireSyncConfig();
    return;
  }
  if (!st || !st.configured) {
    if (!isDesktop) {
      view.innerHTML = `<p class="muted">Senkron bilgisayardaki widget'tan ayarlanır.</p>`;
      return;
    }
    view.innerHTML = syncConfigHtml(null);
    wireSyncConfig();
    return;
  }
  if (!st.signed_in) {
    view.innerHTML = `<div class="card"><h3>Giriş</h3>
      <p class="muted" style="font-size:calc(12px*var(--fs))">Tüm bilgisayarlarınızda aynı e-postayla giriş yapın. E-postanıza 6 haneli bir kod gelir.</p>
      <label class="f"><span>E-posta</span><input id="sy-email" type="email" value="${esc(otpEmail)}"></label>
      <button class="btn" id="sy-send">Kod gönder</button>
      <div id="sy-codebox" style="display:${otpEmail ? "block" : "none"};margin-top:10px">
        <label class="f"><span>Gelen kod</span><input id="sy-code" inputmode="numeric" autocomplete="one-time-code"></label>
        <button class="primary" id="sy-verify">Giriş yap</button>
      </div></div>`;
    document.getElementById("sy-send")!.onclick = async () => {
      otpEmail = (document.getElementById("sy-email") as HTMLInputElement).value.trim();
      try { await invoke("sync_send_code", { email: otpEmail }); say("Kod gönderildi, e-postanızı kontrol edin"); renderDevices(); }
      catch (e) { say(String(e)); }
    };
    const v = document.getElementById("sy-verify");
    if (v) v.onclick = async () => {
      say("Doğrulanıyor…");
      try {
        await invoke("sync_verify", { email: otpEmail, code: (document.getElementById("sy-code") as HTMLInputElement).value });
        sync = await invoke<SyncStatus>("sync_status");
        say("Giriş yapıldı");
        renderDevices();
      } catch (e) { say(String(e)); }
    };
    return;
  }
  const localOpts = profiles.filter((p) => !isWeb(p.provider))
    .map((p) => `<option value="${esc(p.id)}">${esc(profileTitle(p))}</option>`).join("");
  const keyCard = st.has_key ? "" : `<div class="card"><h3>Uçtan uca şifreleme</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Cihazlar arası devirde sohbet içeriği bu parolayla şifrelenir; sunucu okuyamaz.
    Tüm cihazlarınızda <b>aynı</b> parolayı girin. Parola kaydedilmez, yalnızca ondan türetilen anahtar bu cihazda tutulur.</p>
    <label class="f"><span>Parola (en az 8 karakter)</span><input id="sy-pass" type="password" autocomplete="new-password"></label>
    <button class="primary" id="sy-pass-save">Kaydet</button></div>`;
  const devs = [...st.devices].sort((a, b) => Number(b.this_device) - Number(a.this_device) || Number(b.online) - Number(a.online));
  view.innerHTML = (st.error ? `<div class="banner">Senkron hatası: ${esc(st.error)}</div>` : "") + incomingHtml() + keyCard +
    devs.map((d) => {
      const active = d.sessions.filter((s) => s.active);
      const recent = d.sessions.filter((s) => !s.active).slice(0, 3);
      return `<div class="card dev"><h3><span><span class="dot ${d.online ? "on" : ""}"></span>${esc(d.name)}</span>
        <small>${d.this_device ? "bu cihaz · " : ""}${esc(OS_NAME[d.os ?? ""] ?? d.os ?? "")} · ${d.online ? "açık" : ago(d.last_seen)}</small></h3>
        ${d.windows.map(remoteWindowRow).join("") || `<p class="muted">Kota verisi yok</p>`}
        <div class="sec">${active.length} aktif oturum</div>
        ${[...active, ...recent].map((s, si) => `<div class="sess"><span class="dot ${s.active ? "on" : ""}"></span><div>
          <div class="t">${esc(s.title ?? s.session_id.slice(0, 8))}</div>
          <div class="m">${esc(PROVIDER_NAME[s.provider] ?? s.provider)} · ${ago(s.last_activity)}</div>
          ${s.cwd ? `<div class="p" title="${esc(s.cwd)}"><bdi>${esc(s.cwd)}</bdi></div>` : ""}
          ${!d.this_device && d.online && st.has_key && !isWeb(s.provider) ? `<div class="acts"><select data-pullsel="${esc(d.id)}|${si}">${localOpts}</select>
            <button class="btn sm" data-pull="${esc(d.id)}|${si}" title="Kaynak cihaz paketi hazırlayıp şifreli gönderir">Buraya devret</button></div>` : ""}
        </div></div>`).join("")}
        ${d.this_device ? "" : `<div class="acts" style="margin-top:6px"><button class="btn sm" data-forget="${esc(d.id)}">Listeden kaldır</button></div>`}
      </div>`;
    }).join("") +
    `<p class="muted" style="font-size:calc(11px*var(--fs))">${st.backend === "postgres" ? "Postgres · " : st.backend === "mssql" ? "SQL Server · " : st.backend === "mongo" ? "MongoDB · " : "Supabase · "}${esc(st.email ?? "")} · son senkron ${st.last_sync ? ago(st.last_sync) : "—"}
     ${isDesktop ? `· <a href="#" id="sy-edit" style="color:inherit">bağlantıyı değiştir</a>
     · <a href="#" id="sy-out" style="color:inherit">${st.backend !== "supabase" ? "senkronu kapat" : "çıkış"}</a>` : ""}</p>`;
  const ed = document.getElementById("sy-edit");
  if (ed) ed.onclick = (e) => { e.preventDefault(); editingSync = true; renderDevices(); };
  wireIncoming();
  const ps = document.getElementById("sy-pass-save");
  if (ps) ps.onclick = async () => {
    try {
      await invoke("sync_set_passphrase", { passphrase: (document.getElementById("sy-pass") as HTMLInputElement).value });
      sync = await invoke<SyncStatus>("sync_status");
      say("Şifreleme anahtarı kaydedildi");
      renderDevices();
    } catch (e) { say(String(e)); }
  };
  view.querySelectorAll<HTMLButtonElement>("[data-pull]").forEach((b) => (b.onclick = async () => {
    const [devId, idx] = b.dataset.pull!.split("|");
    const dev = devs.find((d) => d.id === devId)!;
    const sess = [...dev.sessions.filter((s) => s.active), ...dev.sessions.filter((s) => !s.active).slice(0, 3)][Number(idx)];
    const to = (view.querySelector(`select[data-pullsel="${CSS.escape(b.dataset.pull!)}"]`) as HTMLSelectElement).value;
    try {
      await invoke("remote_request", { fromDevice: devId, session: sess, toProfile: to });
      say(`İstek gönderildi; ${dev.name} paketi hazırlayınca burada başlatma uyarısı çıkar.`);
    } catch (e) { say(String(e)); }
  }));
  view.querySelectorAll<HTMLButtonElement>("[data-forget]").forEach((b) => (b.onclick = async () => {
    if (!(await ask("Bu cihaz ve kayıtları buluttan silinsin mi? Cihaz hâlâ açıksa bir sonraki senkronda geri gelir."))) return;
    try { await invoke("sync_forget_device", { id: b.dataset.forget }); invoke("refresh"); } catch (e) { say(String(e)); }
  }));
  const out = document.getElementById("sy-out");
  if (out) out.onclick = async (e) => {
    e.preventDefault();
    if (st.backend !== "supabase") {
      if (!(await ask("Senkron kapatılsın mı? (Veritabanındaki kayıtlar silinmez.)"))) return;
      await invoke("sync_disable");
      settings = await invoke<Settings>("get_settings");
    } else await invoke("sync_sign_out");
    sync = await invoke<SyncStatus>("sync_status");
    renderDevices();
  };
}

/** Aynı ağdan telefonla erişim: aç/kapat, adres, QR. */
async function renderLanCard() {
  const el = document.getElementById("lan-card");
  if (!el || !settings) return;
  const info = await invoke<LanInfo>("lan_info");
  el.innerHTML = `<h3>Telefondan erişim (aynı ağ)</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Açınca aynı Wi-Fi'deki telefon veya tabletten kotaları, sohbetleri ve devirleri yönetebilirsin.
    Ayarlar ve senkron bilgileri telefondan değiştirilemez.</p>
    <div class="row2"><label class="chk"><input id="lan-on" type="checkbox" ${settings.lan.enabled ? "checked" : ""}> Açık</label>
      <label class="chk">port <input id="lan-port" type="number" min="1024" max="65535" value="${settings.lan.port}" style="width:80px"></label></div>
    ${info.error ? `<p class="err">⚠ ${esc(info.error)}</p>` : ""}
    ${info.running && info.url ? `<div class="qr">${info.qr_svg ?? ""}</div>
      <p style="font-size:calc(12px*var(--fs));text-align:center">Telefon kamerasıyla QR'ı okut ya da şu adresi aç:<br>
      <b>${esc(info.url.split("#")[0])}</b></p>
      <p class="muted" style="font-size:calc(11px*var(--fs))">QR kod bir erişim anahtarı içerir; kimseyle paylaşma. Bağlantı yerel ağda şifresiz HTTP'dir,
      güvenmediğin ağlarda kapalı tut.</p>
      <button class="btn sm" id="lan-copy">Tam adresi kopyala</button>
      <button class="btn sm" id="lan-new" title="Eski telefon bağlantıları geçersiz olur">Anahtarı yenile</button>`
      : info.enabled ? "" : ""}`;
  const apply = async () => {
    const enabled = (document.getElementById("lan-on") as HTMLInputElement).checked;
    const port = Number((document.getElementById("lan-port") as HTMLInputElement).value) || 47823;
    settings = { ...settings!, lan: { enabled, port } };
    await invoke("save_settings", { settings });
    const r = await invoke<LanInfo>("lan_apply");
    if (r.error) say(r.error);
    renderLanCard();
  };
  (document.getElementById("lan-on") as HTMLInputElement).onchange = apply;
  (document.getElementById("lan-port") as HTMLInputElement).onchange = apply;
  const cp = document.getElementById("lan-copy");
  if (cp) cp.onclick = async () => { await navigator.clipboard.writeText(info.url!); say("Adres kopyalandı"); };
  const nw = document.getElementById("lan-new");
  if (nw) nw.onclick = async () => { await invoke("lan_regenerate"); say("Yeni anahtar üretildi; telefonda QR'ı yeniden okut"); renderLanCard(); };
}

async function renderReport() {
  view.innerHTML = `<p class="muted">Hesaplanıyor…</p>`;
  const now = new Date();
  try {
    const r = await invoke<MonthlyReport>("monthly_report", { year: now.getFullYear(), month: now.getMonth() + 1 });
    const total = r.by_model.reduce((a, x) => a + x.input + x.output + x.cache_read + x.cache_write, 0);
    view.innerHTML = `
      <div class="card"><h3><span>${r.month}</span><small>${fmtTok(total)} token</small></h3>
        <table><tr><th>Araç / model</th><th>Çağrı</th><th>Token</th></tr>
        ${r.by_model.map((x) => `<tr><td>${esc(x.model)}<br><span class="muted">${esc(x.provider)}</span></td>
          <td class="n">${x.calls}</td><td class="n">${fmtTok(x.input + x.output + x.cache_read + x.cache_write)}</td></tr>`).join("")}
        </table></div>
      <div class="card"><h3>Projeler</h3><table>
        ${r.top_projects.map(([p, t]) => `<tr><td title="${esc(p)}">${esc(p.split(/[\\/]/).pop() ?? p)}</td><td class="n">${fmtTok(t)}</td></tr>`).join("")}
      </table></div>
      <div class="card"><h3>Öneriler</h3><ul class="rec">${r.recommendations.map((s) => `<li>${esc(s)}</li>`).join("")}</ul></div>`;
  } catch (e) {
    view.innerHTML = `<p class="muted">Rapor alınamadı: ${esc(String(e))}</p>`;
  }
}

type CostTotals = { usd: number; tokens: number; unknown_tokens: number };
type CostRow = { label: string; today: CostTotals; week: CostTotals; month: CostTotals };
type CostReport = { total: CostRow; by_tool: CostRow[]; by_account: CostRow[]; by_model: CostRow[]; warning: string | null };

/** Fiyatı bilinmeyen token varsa tutar "0 $" gibi görünmesin. */
function fmtUsd(t: CostTotals): string {
  if (t.unknown_tokens && t.unknown_tokens === t.tokens) return "fiyat yok";
  const s = t.usd > 0 && t.usd < 0.01 ? "<$0,01" : `$${t.usd.toLocaleString("tr-TR", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
  return t.unknown_tokens ? `${s}+` : s;
}

function costTable(title: string, rows: CostRow[]): string {
  if (!rows.length) return "";
  const cell = (t: CostTotals) => `<td class="n" title="${fmtTok(t.tokens)} token">${fmtUsd(t)}</td>`;
  return `<div class="card"><h3>${title}</h3><table class="cost">
    <tr><th></th><th>Bugün</th><th>7 gün</th><th>30 gün</th></tr>
    ${rows.map((r) => `<tr><td>${esc(r.label)}<br><span class="muted">${fmtTok(r.month.tokens)} token</span></td>${cell(r.today)}${cell(r.week)}${cell(r.month)}</tr>`).join("")}
  </table></div>`;
}

async function renderCost() {
  view.innerHTML = `<p class="muted">Hesaplanıyor…</p>`;
  try {
    const r = await invoke<CostReport>("cost_report");
    if (tab !== "cost") return;
    const periods: [string, CostTotals][] = [["Bugün", r.total.today], ["7 gün", r.total.week], ["30 gün", r.total.month]];
    const unknown = r.total.month.unknown_tokens;
    view.innerHTML = `
      <div class="card"><div class="totals">
        ${periods.map(([l, t]) => `<div><span class="muted">${l}</span><b>${fmtUsd(t)}</b><span class="muted">${fmtTok(t.tokens)} token</span></div>`).join("")}
      </div>
      <p class="muted hint">Abonelik planlarında gerçek ödeme değildir; API fiyatıyla eşdeğer tahmindir.</p>
      ${unknown ? `<p class="hint">Fiyatı bilinmeyen model: bugün ${fmtTok(r.total.today.unknown_tokens)}, 7 gün ${fmtTok(r.total.week.unknown_tokens)}, 30 gün ${fmtTok(unknown)} token. Bu token'lar tutarlara dahil değil (“+”).</p>` : ""}
      ${r.warning ? `<p class="hint">⚠ ${esc(r.warning)}</p>` : ""}</div>
      ${costTable("Araç", r.by_tool)}${costTable("Hesap", r.by_account)}${costTable("Model", r.by_model)}
      <p class="muted hint">Antigravity ve web sohbetleri token bildirmediği için hesaba katılmaz.</p>`;
  } catch (e) {
    if (tab === "cost") view.innerHTML = `<p class="muted">Maliyet hesaplanamadı: ${esc(String(e))}</p>`;
  }
}

const OUTCOME_LABEL: Record<AutoDecision["outcome"], string> = {
  pending: "bekliyor / yarıda kaldı", suggested: "önerildi", handed_off: "devredildi", failed: "başarısız", no_target: "uygun hedef yok",
};

/** Ayarlardaki "devir geçmişi": son 10 karar ve nedeni (salt okuma). */
async function renderAutoHistory() {
  const el = document.getElementById("s-auto-hist");
  if (!el) return;
  let h: AutoDecision[];
  try { h = await invoke<AutoDecision[]>("auto_handoff_history"); } catch (e) { el.textContent = `Alınamadı: ${e}`; return; }
  el.innerHTML = h.length ? `<ul class="rec">${h.map((d) => `<li><b>${esc(new Date(d.at).toLocaleString())}</b> · ${esc(d.from_label)}
    → ${esc(d.to_label ?? "—")} · <b>${OUTCOME_LABEL[d.outcome] ?? d.outcome}</b><br>${esc(d.session_title ?? d.session_id.slice(0, 8))}: ${esc(d.reason)}
    ${d.outcome === "failed" && d.detail ? `<br>${esc(d.detail)}` : ""}</li>`).join("")}</ul>` : "Henüz karar yok.";
}

function renderSettings() {
  if (!settings) return;
  if (!isDesktop) {
    view.innerHTML = `<div class="card"><h3>Ayarlar</h3><p class="muted" style="font-size:calc(12px*var(--fs))">Ayarlar yalnızca bilgisayardaki widget'tan değiştirilebilir.</p>
      <button class="btn" id="m-forget">Bu telefonun erişimini kaldır</button></div>`;
    document.getElementById("m-forget")!.onclick = () => { localStorage.removeItem("takip-lan-token"); location.reload(); };
    return;
  }
  const s = settings;
  view.innerHTML = `<div class="card"><h3>Kurulum</h3>
    <div class="tools"><button class="btn" id="s-wizard">Sihirbazı yeniden aç</button>
    <button class="btn" id="s-sync">Senkron ayarları (dene / şema kur)</button></div>
  </div>
  <div class="card"><h3>Kota bitmeden devir</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Aktif sohbetin kotası dolmak üzereyken (oturum başına bir kez) başka araca ya da hesaba devreder. Kaynak oturum kapatılmaz.</p>
    <label class="f"><span>Kip</span>
      <select id="s-auto">
        <option value="off">Kapalı</option>
        <option value="suggest">Öner — bildirim + "Şimdi devret" kartı</option>
        <option value="auto">Sormadan otomatik devret</option>
      </select></label>
    <div class="remrow"><label>kullanım <input id="s-th" type="number" min="50" max="100" value="${s.auto_handoff.threshold_percent}">% olunca</label>
      <label>ya da bu hızla <input id="s-auto-min" type="number" min="1" value="${s.auto_handoff.minutes_left}"> dk içinde bitecekse</label></div>
    <label class="f"><span>Hedef sırası (profil ya da araç kimlikleri, virgülle; boş = kotası en boş)</span><input id="s-auto-targets" value="${esc(s.auto_handoff.targets.join(", "))}" placeholder="${esc(profiles.filter((p) => !isWeb(p.provider)).map((p) => p.id).slice(0, 3).join(", "))}"></label>
    <details><summary class="muted" style="font-size:calc(12px*var(--fs))">Devir geçmişi (son 10)</summary><div id="s-auto-hist" class="muted" style="font-size:calc(12px*var(--fs))">Yükleniyor…</div></details>
  </div>
  <div class="card">
    <label class="f"><span>Başka cihazdan gelen devirler</span>
      <select id="s-mode">
        <option value="manual">Onay iste (yalnızca göster)</option>
        <option value="notify">Bildirim + onay iste</option>
        <option value="auto">Sormadan başlat</option>
      </select></label>
    <label class="f"><span>Elle devirde önerilen araç sırası (araç kimlikleri, virgülle)</span><input id="s-order" value="${esc(s.handoff_order.join(", "))}"></label>
    <label class="f"><span>Gemini CLI günlük istek limiti (boş = bilinmiyor)</span><input id="s-gem" type="number" min="1" value="${s.gemini_daily_limit ?? ""}"></label>
    <label class="f"><span>Yenileme (sn)</span><input id="s-ref" type="number" min="10" value="${s.refresh_seconds}"></label>
    <label class="f"><span>Pencerenin açılacağı yer</span>
      <select id="s-pos">
        <option value="remember">Hatırla — bıraktığım yerde aç</option>
        <option value="top_right">Sağ üst köşe</option>
        <option value="bottom_right">Sağ alt köşe</option>
      </select></label>
    <label class="f"><span>Tema</span>
      <select id="s-theme">
        <option value="system">Sistem</option>
        <option value="light">Açık</option>
        <option value="dark">Koyu</option>
      </select></label>
    <label class="f"><span>Yazı boyutu</span>
      <select id="s-font">
        <option value="small">Küçük</option>
        <option value="normal">Normal</option>
        <option value="large">Büyük</option>
      </select></label>
    <label class="f"><span>Arka plan opaklığı: <b id="s-op-v">%${s.opacity}</b></span><input id="s-op" type="range" min="60" max="100" step="5" value="${s.opacity}"></label>
    <label class="f"><input id="s-compact" type="checkbox" ${s.compact ? "checked" : ""}> Kompakt mod (mini çubuk)</label>
    <label class="f"><input id="s-top" type="checkbox" ${s.always_on_top ? "checked" : ""}> Her zaman üstte</label>
    <label class="f"><input id="s-blur" type="checkbox" ${s.hide_on_blur ? "checked" : ""}> Başka yere tıklayınca gizle</label>
    <label class="f"><span>Göster/gizle kısayolu (boş = kapalı)</span><input id="s-key" value="${esc(s.shortcut)}"></label>
    <p id="s-key-err" class="muted" style="font-size:calc(12px*var(--fs));color:var(--bad)" hidden></p>
    <label class="f"><input id="s-share" type="checkbox" ${s.sync_account_details ? "checked" : ""}> Hesap e-postası ve planı diğer cihazlarımda görünsün</label>
    <h3 style="margin-top:12px">Bildirimler</h3>
    <label class="f"><input id="s-ntf" type="checkbox" ${s.notifications.enabled ? "checked" : ""}> Bildirimler açık (otomatik devir dahil)</label>
    <label class="f"><input id="s-ntf-th" type="checkbox" ${s.notifications.thresholds ? "checked" : ""}> Kota eşiği aşılınca</label>
    <label class="f"><span>Eşikler (%, virgülle)</span><input id="s-ntf-levels" value="${esc(s.notifications.threshold_percents.join(", "))}"></label>
    <label class="f"><input id="s-ntf-reset" type="checkbox" ${s.notifications.reset ? "checked" : ""}> Eşiği geçmiş kota yenilenince</label>
    <label class="f"><input id="s-ntf-ctx" type="checkbox" ${s.notifications.context ? "checked" : ""}> Sohbetin bağlamı uyarı düzeyine geçince</label>
    <label class="f"><input id="s-ntf-unused" type="checkbox" ${s.notifications.unused ? "checked" : ""}> Kullanılmamış kota (kuralları aşağıda)</label>
    <label class="f"><input id="s-ntf-quiet" type="checkbox" ${s.notifications.quiet.enabled ? "checked" : ""}> Sessiz saatler (kaçanlar bitişte tek özet olur)</label>
    <div class="remrow"><label>başlangıç <input id="s-ntf-from" type="time" value="${hhmm(s.notifications.quiet.start_minute)}"></label>
      <label>bitiş <input id="s-ntf-to" type="time" value="${hhmm(s.notifications.quiet.end_minute)}"></label></div>
    <div class="tools"><button class="btn" id="s-ntf-test">Deneme bildirimi gönder</button></div>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Bildirim görünmüyorsa: macOS Sistem Ayarları → Bildirimler → TakipWidget (geliştirme sürümünde "Script Editor") → "Bildirimlere İzin Ver"i açın; Odak / Rahatsız Etme kapalı olsun. Uygulama izin durumunu okuyamaz.</p>
    <h3 style="margin-top:12px">Kullanılmamış kota uyarısı</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">Pencere sıfırlanmak üzereyken hâlâ kullanılabilir hakkın varsa bildirir.</p>
    <label class="f"><input id="s-rem" type="checkbox" ${s.reminder.enabled ? "checked" : ""}> Açık</label>
    ${(["five_hour", "weekly"] as const).map((k) => {
      const r = s.reminder[k];
      const unit = k === "weekly" ? 60 : 1;
      return `<div class="remrow"><label class="chk"><input id="s-rem-${k}" type="checkbox" ${r.enabled ? "checked" : ""}> ${k === "weekly" ? "Haftalık" : "5 saatlik"}</label>
        <label>sıfırlanmaya <input id="s-rem-${k}-t" type="number" min="1" value="${Math.round(r.before_minutes / unit)}"> ${k === "weekly" ? "saat" : "dk"} kala,</label>
        <label>en az <input id="s-rem-${k}-p" type="number" min="1" max="100" value="${r.min_remaining_percent}">% kaldıysa</label></div>`;
    }).join("")}
    <h3 style="margin-top:12px">Öneriler</h3>
    <label class="f"><span>"Yeni sohbet aç" önerisi: bağlam doluluğu (%)</span><input id="s-adv-ctx" type="number" min="1" max="100" value="${s.advice.context_info_percent}"></label>
    <label class="f"><span>Uyarıya dönüşme (%)</span><input id="s-adv-ctxw" type="number" min="1" max="100" value="${s.advice.context_warn_percent}"></label>
    <label class="f"><span>Çok harcayan sohbet: 24 saatte (milyon token)</span><input id="s-adv-tok" type="number" min="1" step="any" value="${s.advice.heavy_session_tokens / 1e6}"></label>
    <button class="primary" id="s-save">Kaydet</button>
    <p class="muted" style="font-size:calc(11px*var(--fs))">Araç kimlikleri: ${Object.keys(PROVIDER_NAME).join(", ")}</p>
  </div>
  <div class="card" id="lan-card"></div>
  <div class="card"><h3>Tarayıcı eklentisi</h3>
    <p class="muted" style="font-size:calc(12px*var(--fs))">claude.ai / ChatGPT / Gemini web sohbetlerini takip etmek ve devretmek için
    <code>extension/</code> klasörünü tarayıcıya yükleyin, sonra bu eşleştirme anahtarını eklentinin ayarlarına yapıştırın.</p>
    <div class="row2"><input id="s-bridge" readonly value="(gizli)"><button class="btn" id="s-bridge-show" style="flex:0 0 auto">Göster</button>
    <button class="btn" id="s-bridge-copy" style="flex:0 0 auto">Kopyala</button></div>
  </div>`;
  renderLanCard();
  document.getElementById("s-wizard")!.onclick = () => openWizard();
  document.getElementById("s-sync")!.onclick = () => {
    editingSync = true;
    document.querySelector<HTMLButtonElement>('nav button[data-tab="devices"]')!.click();
  };
  const getTok = () => invoke<string>("bridge_token");
  document.getElementById("s-bridge-show")!.onclick = async () => ((document.getElementById("s-bridge") as HTMLInputElement).value = await getTok());
  document.getElementById("s-bridge-copy")!.onclick = async () => { await navigator.clipboard.writeText(await getTok()); say("Eşleştirme anahtarı kopyalandı"); };
  (document.getElementById("s-mode") as HTMLSelectElement).value = s.handoff_mode;
  (document.getElementById("s-auto") as HTMLSelectElement).value = s.auto_handoff.mode;
  renderAutoHistory();
  document.getElementById("s-ntf-test")!.onclick = async () => {
    try {
      say(await invoke<string>("test_notification"));
    } catch (e) { say(String(e)); }
  };
  (document.getElementById("s-pos") as HTMLSelectElement).value = s.window_position;
  (document.getElementById("s-theme") as HTMLSelectElement).value = s.theme;
  (document.getElementById("s-font") as HTMLSelectElement).value = s.font_size;
  document.getElementById("s-op")!.oninput = (e) => (document.getElementById("s-op-v")!.textContent = `%${(e.target as HTMLInputElement).value}`);
  showShortcutError();
  document.getElementById("s-save")!.onclick = async () => {
    const val = (id: string) => (document.getElementById(id) as HTMLInputElement).value;
    const next: Settings = {
      ...s,
      handoff_mode: val("s-mode") as Mode,
      handoff_threshold: Number(val("s-th")),
      auto_handoff: {
        mode: val("s-auto") as AutoMode,
        threshold_percent: Number(val("s-th")),
        minutes_left: Number(val("s-auto-min")),
        targets: val("s-auto-targets").split(",").map((x) => x.trim()).filter(Boolean),
      },
      handoff_order: val("s-order").split(",").map((x) => x.trim()).filter(Boolean),
      gemini_daily_limit: val("s-gem") ? Number(val("s-gem")) : null,
      refresh_seconds: Number(val("s-ref")),
      always_on_top: (document.getElementById("s-top") as HTMLInputElement).checked,
      window_position: val("s-pos") as Settings["window_position"],
      hide_on_blur: (document.getElementById("s-blur") as HTMLInputElement).checked,
      shortcut: val("s-key").trim(),
      theme: val("s-theme") as Settings["theme"],
      font_size: val("s-font") as Settings["font_size"],
      opacity: Number(val("s-op")),
      compact: (document.getElementById("s-compact") as HTMLInputElement).checked,
      sync_account_details: (document.getElementById("s-share") as HTMLInputElement).checked,
      advice: {
        ...s.advice,
        context_info_percent: Number(val("s-adv-ctx")),
        context_warn_percent: Number(val("s-adv-ctxw")),
        heavy_session_tokens: Math.round(Number(val("s-adv-tok")) * 1e6),
      },
      notifications: {
        enabled: (document.getElementById("s-ntf") as HTMLInputElement).checked,
        thresholds: (document.getElementById("s-ntf-th") as HTMLInputElement).checked,
        threshold_percents: val("s-ntf-levels").split(",").map((x) => Math.round(Number(x.trim()))).filter((x) => x >= 1 && x <= 100),
        reset: (document.getElementById("s-ntf-reset") as HTMLInputElement).checked,
        context: (document.getElementById("s-ntf-ctx") as HTMLInputElement).checked,
        unused: (document.getElementById("s-ntf-unused") as HTMLInputElement).checked,
        quiet: {
          enabled: (document.getElementById("s-ntf-quiet") as HTMLInputElement).checked,
          start_minute: minutesOf(val("s-ntf-from"), s.notifications.quiet.start_minute),
          end_minute: minutesOf(val("s-ntf-to"), s.notifications.quiet.end_minute),
        },
      },
      reminder: {
        enabled: (document.getElementById("s-rem") as HTMLInputElement).checked,
        five_hour: {
          enabled: (document.getElementById("s-rem-five_hour") as HTMLInputElement).checked,
          before_minutes: Number(val("s-rem-five_hour-t")),
          min_remaining_percent: Number(val("s-rem-five_hour-p")),
        },
        weekly: {
          enabled: (document.getElementById("s-rem-weekly") as HTMLInputElement).checked,
          before_minutes: Number(val("s-rem-weekly-t")) * 60,
          min_remaining_percent: Number(val("s-rem-weekly-p")),
        },
      },
    };
    await invoke("save_settings", { settings: next });
    settings = next;
    applyAppearance();
    say("Ayarlar kaydedildi");
    await showShortcutError();
  };
}

// ---- ilk kurulum sihirbazı ----
const WIZARD_STEPS = ["Araçlar", "Hesaplar", "Senkron", "Görünüm"];
interface Wizard {
  step: number; busy: boolean;
  tools: DetectedTool[] | null; apps: DesktopApp[]; profiles: Profile[];
  /** null = "Şimdilik yok". */
  backend: Backend | null; sync: SyncSettings | null; syncDirty: boolean;
  compact: boolean; theme: Settings["theme"]; shortcut: string;
  adding: string | null;
}
let wiz: Wizard | null = null;
const wizardEl = document.getElementById("wizard")!;

async function openWizard() {
  if (!settings || !isDesktop || wiz) return;
  const w: Wizard = wiz = {
    step: 0, busy: false, tools: null, apps: [], profiles,
    backend: settings.sync?.backend ?? null, sync: settings.sync, syncDirty: false,
    compact: settings.compact, theme: settings.theme, shortcut: settings.shortcut,
    adding: null,
  };
  // Sihirbaz mini çubuğa sığmaz: ayara dokunmadan geçici olarak geniş görünüm.
  await invoke("set_wizard", { open: true });
  applyAppearance();
  document.body.classList.add("wizarding");
  view.innerHTML = "";
  wizardEl.hidden = false;
  renderWizard();
  try {
    [w.tools, w.apps, w.profiles] = await Promise.all([
      invoke<DetectedTool[]>("detect_tools"),
      invoke<DesktopApp[]>("desktop_apps").catch(() => [] as DesktopApp[]),
      invoke<Profile[]>("list_profiles"),
    ]);
  } catch (e) { w.tools = []; say(`Araçlar algılanamadı: ${e}`); }
  // Senkron / görünüm adımında yazılanları bozma.
  if (wiz === w && w.step < 2) renderWizard();
}

async function closeWizard() {
  await invoke("set_wizard", { open: false });
  wiz = null;
  wizardEl.hidden = true;
  wizardEl.innerHTML = "";
  document.body.classList.remove("wizarding");
  render();
}

function wizardToolsHtml(w: Wizard): string {
  if (!w.tools) return `<p class="muted">Algılanıyor…</p>`;
  const row = (name: string, ok: boolean) =>
    `<div class="prof"><span class="dot ${ok ? "on" : ""}"></span><span class="n">${esc(name)}</span><span class="muted">${ok ? "bulundu" : "bulunamadı"}</span></div>`;
  return `<div class="card"><h3>Komut satırı araçları</h3>${w.tools.map((t) => row(PROVIDER_NAME[t.provider] ?? t.name, t.installed)).join("")}</div>
    <div class="card"><h3>Masaüstü uygulamaları</h3>${w.apps.map((a) => row(a.name, a.installed)).join("") || `<p class="muted">Algılanamadı.</p>`}</div>
    <p class="muted hint">"Bulunamadı": araç kurulu değil ya da henüz hiç kullanılmamış. Sonradan kurarsanız kendiliğinden görünür.</p>`;
}

function wizardAccountsHtml(w: Wizard): string {
  if (!w.tools) return `<p class="muted">Algılanıyor…</p>`;
  return `<p class="muted hint">Her aracın varsayılan hesabı kullanılır. İkinci bir hesabınız varsa ekleyin (isteğe bağlı).</p>` +
    w.tools.map((t) => {
      const extra = w.profiles.filter((p) => p.provider === t.provider && p.home);
      const who = !t.installed ? "kurulu değil" : accountLine(t.account) || "hesap bilgisi okunamadı";
      return `<div class="card"><h3>${esc(PROVIDER_NAME[t.provider] ?? t.name)}</h3>
        <div class="prof"><span class="n">varsayılan <small class="muted">${esc(who)}</small></span></div>
        ${extra.map((p) => `<div class="prof"><span class="n">${esc(p.name)}</span><button class="btn sm" data-wopen="${esc(p.id)}" title="Terminalde aç ve giriş yap">Aç</button></div>`).join("")}
        ${t.provider === "antigravity" ? "" : w.adding === t.provider
          ? `<div class="row2"><input id="w-name" placeholder="ad (ör. is, kisisel)"><button class="btn go" data-wadd="${t.provider}" style="flex:0 0 auto">Ekle</button></div>`
          : `<button class="btn sm" data-wnew="${t.provider}">+ Yeni hesap</button>`}
      </div>`;
    }).join("");
}

function wizardSyncHtml(w: Wizard): string {
  const opts: [Backend | "", string][] = [["", "Şimdilik yok"], ["supabase", "Supabase"], ["postgres", "Postgres"], ["mssql", "MSSQL"], ["mongo", "MongoDB"]];
  const c = w.backend ? { ...(w.sync ?? emptySync(w.backend)), backend: w.backend } : null;
  return `<div class="card"><h3>Cihazlar arası senkron</h3>
    <div class="seg wrap">${opts.map(([k, l]) => `<button data-wbe="${k}" class="${(w.backend ?? "") === k ? "on" : ""}">${l}</button>`).join("")}</div>
    ${c ? syncFieldsHtml(c) + syncToolsHtml(c.backend) + `<p class="muted hint">İleri deyince bu ayar kaydedilir.${c.backend === "supabase" ? " E-postayla girişi sonra Cihaz sekmesinden yaparsınız." : ""}</p>`
      : `<p class="muted hint">${settings?.sync ? "Kayıtlı senkron ayarınız değişmez." : "Sonradan Cihaz sekmesinden bağlayabilirsiniz."}</p>`}
  </div>`;
}

function wizardLookHtml(w: Wizard): string {
  return `<div class="card"><h3>Görünüm</h3>
    <div class="seg"><button data-wcompact="" class="${w.compact ? "" : "on"}">Geniş</button><button data-wcompact="1" class="${w.compact ? "on" : ""}">Kompakt</button></div>
    <label class="f"><span>Tema</span><select id="w-theme">
      <option value="system">Sistem</option><option value="light">Açık</option><option value="dark">Koyu</option></select></label>
    <label class="f"><span>Göster/gizle kısayolu (boş = kapalı)</span><input id="w-key" value="${esc(w.shortcut)}"></label>
  </div>`;
}

function renderWizard() {
  const w = wiz;
  if (!w) return;
  const last = w.step === WIZARD_STEPS.length - 1;
  const body = [wizardToolsHtml, wizardAccountsHtml, wizardSyncHtml, wizardLookHtml][w.step](w);
  wizardEl.innerHTML = `<div class="wz-head"><b>Kurulum · ${WIZARD_STEPS[w.step]}</b><span class="muted">${w.step + 1} / ${WIZARD_STEPS.length}</span></div>
    <div class="wz-body">${body}</div>
    <div class="wz-nav"><button class="btn" id="w-skip" title="Sihirbazı kapat; Ayar'dan yeniden açılabilir">Atla</button><span></span>
      <button class="btn" id="w-back" ${w.step ? "" : "disabled"}>Geri</button>
      <button class="btn go" id="w-next">${last ? "Bitir" : "İleri"}</button></div>`;
  wireWizard(w);
}

/** Yeniden çizmeden önce formda yazılanları sakla. */
function keepWizardInput(w: Wizard) {
  if (w.step === 2 && w.backend) w.sync = readSyncForm(wizardEl, w.backend, w.sync);
  if (w.step === 3) {
    w.theme = wizardEl.querySelector<HTMLSelectElement>("#w-theme")!.value as Settings["theme"];
    w.shortcut = wizardEl.querySelector<HTMLInputElement>("#w-key")!.value.trim();
  }
}

function wireWizard(w: Wizard) {
  const $ = <T extends HTMLElement = HTMLButtonElement>(q: string) => wizardEl.querySelector<T>(q);
  const all = (q: string) => wizardEl.querySelectorAll<HTMLButtonElement>(q);
  $("#w-skip")!.onclick = () => finishWizard(w, false);
  $("#w-back")!.onclick = () => { keepWizardInput(w); w.step--; renderWizard(); };
  $("#w-next")!.onclick = async () => {
    if (w.busy) return;
    keepWizardInput(w);
    if (w.step === WIZARD_STEPS.length - 1) return finishWizard(w, true);
    if (w.step === 2 && w.backend && (w.syncDirty || w.backend !== settings?.sync?.backend)) {
      w.busy = true;
      all(".wz-nav button").forEach((b) => (b.disabled = true));
      say("Bağlanılıyor…");
      try {
        await invoke("sync_configure", { cfg: w.sync });
        settings = await invoke<Settings>("get_settings");
        sync = await invoke<SyncStatus>("sync_status");
        w.sync = settings.sync;
        w.syncDirty = false;
        say("Senkron kaydedildi");
      } catch (e) {
        w.busy = false;
        say(String(e));
        if (wiz === w) renderWizard();
        return;
      }
      w.busy = false;
    }
    if (wiz !== w) return;
    w.step++;
    renderWizard();
  };
  all("[data-wnew]").forEach((b) => (b.onclick = () => { w.adding = b.dataset.wnew!; renderWizard(); $<HTMLInputElement>("#w-name")!.focus(); }));
  all("[data-wadd]").forEach((b) => (b.onclick = async () => {
    try {
      await invoke("add_profile", { provider: b.dataset.wadd, name: $<HTMLInputElement>("#w-name")!.value });
      w.profiles = profiles = await invoke<Profile[]>("list_profiles");
      w.adding = null;
      say("Hesap eklendi; “Aç” ile giriş yapın");
      renderWizard();
      invoke("refresh");
    } catch (e) { say(String(e)); }
  }));
  all("[data-wopen]").forEach((b) => (b.onclick = async () => {
    try { await invoke("launch_profile", { id: b.dataset.wopen, cwd: null }); say("Terminal açıldı"); } catch (e) { say(String(e)); }
  }));
  all("[data-wbe]").forEach((b) => (b.onclick = () => {
    keepWizardInput(w);
    w.backend = (b.dataset.wbe || null) as Backend | null;
    renderWizard();
  }));
  if (w.step === 2 && w.backend) {
    const backend = w.backend;
    wizardEl.querySelectorAll<HTMLInputElement>(".wz-body input").forEach((i) => (i.oninput = () => (w.syncDirty = true)));
    wireSyncTools(wizardEl, () => readSyncForm(wizardEl, backend, w.sync));
  }
  all("[data-wcompact]").forEach((b) => (b.onclick = () => {
    keepWizardInput(w);
    w.compact = !!b.dataset.wcompact;
    renderWizard();
  }));
  const theme = $<HTMLSelectElement>("#w-theme");
  if (theme) theme.value = w.theme;
}

/** Bitir: görünüm seçimlerini uygular. Atla: hiçbir şeyi değiştirmez. İkisi de sihirbazı bir daha açmaz. */
async function finishWizard(w: Wizard, apply: boolean) {
  if (!settings || w.busy) return;
  const next: Settings = {
    ...settings, onboarded: true,
    ...(apply ? { theme: w.theme, shortcut: w.shortcut, compact: w.compact } : {}),
  };
  w.busy = true;
  try {
    await invoke("save_settings", { settings: next });
    settings = next;
  } catch (e) {
    w.busy = false;
    return say(`Kaydedilemedi: ${e}`);
  }
  await closeWizard();
  applyAppearance();
  const err = await invoke<string | null>("shortcut_error");
  say(err ?? (apply ? "Kurulum tamamlandı" : "Sihirbaz atlandı; Ayar'dan yeniden açabilirsiniz"));
}

async function showShortcutError() {
  const e = await invoke<string | null>("shortcut_error");
  const el = document.getElementById("s-key-err");
  if (!el) return;
  el.textContent = e ?? "";
  el.hidden = !e;
}

function render() {
  if (tab === "usage") renderUsage();
  else if (tab === "sessions") renderChats();
  else if (tab === "advice") { renderAdvice(); loadAdvice(); }
  else if (tab === "accounts") renderAccounts();
  else if (tab === "devices") renderDevices();
  else if (tab === "report") renderReport();
  else if (tab === "cost") renderCost();
  else renderSettings();
}

function onSnapshot(s: Snapshot) {
  snap = s;
  document.getElementById("device")!.textContent = s.device;
  say(`Güncellendi ${new Date(s.taken_at).toLocaleTimeString("tr-TR")}`);
  renderMini();
  if (tab === "usage" || tab === "sessions") render();
  // Sayaç her sekmede güncel kalsın; arka planda en çok dakikada bir hesapla.
  if (tab === "advice" || Date.now() - adviceAt > 60_000) loadAdvice();
}

// ---- olaylar ----
document.querySelectorAll<HTMLButtonElement>("nav button").forEach((b) => {
  b.onclick = () => {
    document.querySelectorAll("nav button").forEach((x) => x.classList.remove("on"));
    b.classList.add("on");
    tab = b.dataset.tab!;
    view.scrollTop = 0;
    render();
  };
});
document.getElementById("btn-refresh")!.onclick = async () => {
  say("Yenileniyor…");
  onSnapshot(await invoke<Snapshot>("refresh"));
};
if (isDesktop) {
  document.getElementById("btn-compact")!.onclick = () => setCompact(true);
  // Mini çubuk: sürükleyerek taşı, çift tıklayarak genişlet. (Tauri'nin sürükleme
  // bölgesi çift tıkta pencereyi büyüttüğü için elle yapılıyor.)
  let down: { x: number; y: number } | null = null;
  mini.onmousedown = (e) => (down = e.button === 0 && !(e.target as HTMLElement).closest("button") ? { x: e.screenX, y: e.screenY } : null);
  mini.onmouseup = () => (down = null);
  mini.onmousemove = async (e) => {
    if (!down || e.buttons !== 1 || Math.hypot(e.screenX - down.x, e.screenY - down.y) < 4) return;
    down = null;
    (await import("@tauri-apps/api/window")).getCurrentWindow().startDragging();
  };
  mini.ondblclick = () => setCompact(false);
  document.getElementById("btn-hide")!.onclick = async () => (await import("@tauri-apps/api/window")).getCurrentWindow().hide();
} else {
  document.body.classList.add("web");
  document.getElementById("btn-hide")!.remove();
  document.getElementById("btn-compact")!.remove();
}

// Geri sayımları tazele.
setInterval(() => { renderMini(); if (tab === "usage") renderUsage(); }, 30_000);

(async () => {
  if (!hasLanToken()) {
    view.innerHTML = `<div class="card"><h3>Eşleştirme gerekli</h3><p class="muted">Bilgisayardaki widget'ta Ayar → “Telefondan erişim” bölümündeki QR kodu okutun.</p></div>`;
    return;
  }
  try {
    settings = await invoke<Settings>("get_settings");
  } catch (e) {
    view.innerHTML = `<div class="card"><h3>Bağlanılamadı</h3><p class="muted">${esc(String(e))}</p>
      <p class="muted" style="font-size:calc(12px*var(--fs))">QR kodu yeniden okutun ya da widget'ın açık olduğundan emin olun.</p></div>`;
    return;
  }
  // Sayfa sihirbaz açıkken yeniden yüklendiyse geçici görünüm kalmasın.
  if (isDesktop) await invoke("set_wizard", { open: false });
  applyAppearance();
  profiles = await invoke<Profile[]>("list_profiles");
  triggers = await invoke<Trigger[]>("pending_triggers");
  await listen<Snapshot>("snapshot", (e) => onSnapshot(e.payload));
  sync = await invoke<SyncStatus>("sync_status");
  incoming = await invoke<RemoteHandoff[]>("incoming_handoffs");
  await listen<RemoteHandoff[]>("incoming", (e) => {
    incoming = e.payload;
    renderMini();
    if (tab === "usage") renderUsage();
    else if (tab === "devices") renderDevices();
  });
  await listen<SyncStatus>("sync", (e) => {
    sync = e.payload;
    // Giriş formu doldurulurken yeniden çizme.
    if (tab === "devices" && sync.signed_in && !editingSync) renderDevices();
    else if (tab === "sessions") renderChats();
  });
  await listen<Trigger[]>("triggers", (e) => {
    triggers = e.payload;
    renderMini();
    if (tab === "usage") renderUsage();
    else if (tab === "advice" && !(document.activeElement instanceof HTMLSelectElement)) renderAdvice();
    updateAdviceBadge();
  });
  await listen<AutoDecision[]>("auto-handoff", () => { if (tab === "settings") renderAutoHistory(); });
  chats = await invoke<ChatEntry[]>("chat_results");
  await listen<ChatEntry[]>("chats", (e) => {
    chats = e.payload;
    if (tab === "sessions") renderChats();
  });
  await listen<{ title: string; body: string }[]>("reminders", (e) => {
    const r = e.payload[e.payload.length - 1];
    if (r) say(`${r.title}: ${r.body}`);
  });
  // Bildirime tıklandı: ilgili sekme (sihirbaz açıkken karışma).
  if (isDesktop) await listen<string>("goto", async (e) => {
    if (wiz) return;
    if (settings?.compact) await setCompact(false);
    document.querySelector<HTMLButtonElement>(`nav button[data-tab="${e.payload}"]`)?.click();
  });
  // Tepsi menüsünden değişen ayar.
  await listen<Settings>("settings", (e) => {
    const wasCompact = settings?.compact;
    settings = e.payload;
    applyAppearance();
    if (wasCompact && !settings.compact) render();
    const compact = document.getElementById("s-compact") as HTMLInputElement | null;
    if (compact) compact.checked = settings.compact;
    const top = document.getElementById("s-top") as HTMLInputElement | null;
    // Formun tamamını yeniden çizme: kaydedilmemiş alanlar korunsun.
    if (top) top.checked = settings.always_on_top;
  });
  const s = await invoke<Snapshot | null>("snapshot");
  if (s) onSnapshot(s);
  else render();
  if (isDesktop && !settings.onboarded) await openWizard();
})();
