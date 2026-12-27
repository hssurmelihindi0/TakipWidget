const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
const SITE_NAME = { claude_web: "claude.ai", chatgpt_web: "ChatGPT", gemini_web: "Gemini" };
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const send = (m) => new Promise((res) => api.runtime.sendMessage(m, res));

$("opts").onclick = (e) => { e.preventDefault(); api.runtime.openOptionsPage(); };

(async () => {
  const ping = await send({ type: "ping" });
  $("conn").innerHTML = ping?.ok
    ? `<span class="dot ok"></span>Bağlı: ${esc(ping.device)}`
    : `<span class="dot"></span>${esc(ping?.error || "Widget'a ulaşılamadı — TakipWidget açık mı?")}`;
  if (!ping?.ok) return;

  const [tab] = await api.tabs.query({ active: true, currentWindow: true });
  let chat = null;
  try { chat = await api.tabs.sendMessage(tab.id, { type: "extract" }); } catch {}
  if (!chat) return;
  $("ctitle").textContent = chat.title || "Adsız sohbet";
  $("csite").textContent = `${SITE_NAME[chat.site]} · ${chat.messages.length} mesaj`;

  const t = await send({ type: "targets" });
  if (!t?.ok) { $("msg").textContent = t?.error || "Hedefler alınamadı"; return; }
  $("target").innerHTML = t.targets
    .map((x, i) => `<option value="${i}">${esc(x.label)}${x.device ? " · " + esc(x.device_name) : ""}</option>`)
    .join("");
  $("target").disabled = !t.targets.length;
  $("go").disabled = !t.targets.length || !chat.messages.length;
  if (!t.targets.length) $("msg").textContent = "Kurulu bir hedef araç bulunamadı.";

  $("go").onclick = async () => {
    const x = t.targets[Number($("target").value)];
    $("go").disabled = true;
    $("msg").textContent = "Devrediliyor…";
    const r = await send({ type: "handoff", payload: { ...chat, to_profile: x.profile, to_device: x.device } });
    $("msg").textContent = r?.ok
      ? (r.sent ? `${x.device_name} cihazına şifreli gönderildi.` : r.launched ? "Hedef araç yeni terminalde açıldı." : `Paket yazıldı: ${r.package}`)
      : `Hata: ${r?.error}`;
    $("go").disabled = false;
  };
})();
