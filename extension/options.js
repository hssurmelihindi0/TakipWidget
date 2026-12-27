const api = globalThis.browser ?? globalThis.chrome;
const $ = (id) => document.getElementById(id);
api.storage.local.get("token").then(({ token }) => { if (token) $("token").value = token; });
$("save").onclick = async () => {
  await api.storage.local.set({ token: $("token").value.trim() });
  const r = await new Promise((res) => api.runtime.sendMessage({ type: "ping" }, res));
  $("msg").textContent = r?.ok ? `Bağlandı: ${r.device}` : `Bağlanamadı: ${r?.error}`;
};
