"use strict";
const endpoint = "/tv-photos/api";
const message = document.querySelector("#message");
let busy = false;
const labels = {
  cache_full: t('photos.full'),
  google_authorization_required: t('photos.reconnect'),
  selection_expired: t('photos.expired'),
  google_rate_limited: t('photos.limited'),
  no_photos_selected: t('photos.empty'),
  invalid_image: t('photos.image'),
  source_owned_by_other_user: t('photos.owner'),
  google_not_configured: t('photos.setup')
};
async function request(path, method = "GET") {
  const response = await fetch(endpoint + path, {method, credentials: "same-origin", cache: "no-store", headers: {"Accept": "application/json"}});
  let body;
  try { body = await response.json(); } catch (_) { throw new Error("access_required"); }
  if (!response.ok) throw new Error(body.error || "unavailable");
  return body;
}
function button(text, action, disabled, secondary = false) {
  const element = document.createElement("button");
  element.textContent = text;
  element.disabled = disabled;
  if (secondary) element.className = "secondary";
  element.addEventListener("click", action);
  return element;
}
async function act(source, operation) {
  if (busy) return;
  busy = true;
  message.textContent = operation === "connect" ? t('photos.opening') : t('photos.preparing');
  try {
    const data = await request(`/sources/${source}/${operation}`, "POST");
    if (operation === "connect") { window.location.assign(data.url); return; }
    render(data);
  } catch (error) { message.textContent = labels[error.message] || t('photos.failed'); }
  finally { busy = false; }
}
function render(data) {
  document.querySelector("#count").textContent = data.photoCount;
  message.textContent = !data.googleConfigured ? labels.google_not_configured : data.pairedDevices === 0 ? t('photos.tv_setup') : t('photos.automatic');
  const container = document.querySelector("#sources");
  container.replaceChildren();
  for (const source of data.sources) {
    const card = document.createElement("article"); card.className = "card";
    const heading = document.createElement("h2"); heading.textContent = source.label;
    const status = document.createElement("p");
    const pending = ["picking", "importing"].includes(source.phase);
    if (!source.allowed) status.textContent = t('photos.owned_count',{count:source.count});
    else if (source.phase === "importing") status.textContent = t('photos.imported',{count:source.imported});
    else if (source.phase === "picking") status.textContent = t('photos.pick_help');
    else if (source.error) status.textContent = labels[source.error] || t('photos.transfer_failed');
    else status.textContent = source.connected ? t('photos.count',{count:source.count}) : t('photos.connect_help');
    const actions = document.createElement("div"); actions.className = "actions";
    const disabled = !source.allowed || !data.googleConfigured || pending;
    if (source.connected) actions.append(button(t('photos.choose'), () => act(source.id, "select"), disabled));
    if (source.pickerUrl) {
      const link = document.createElement("a"); link.className = "picker"; link.textContent = t('photos.open_google');
      link.href = source.pickerUrl; link.target = "_blank"; link.rel = "noopener noreferrer"; actions.append(link);
    }
    actions.append(button(source.connected ? t('photos.reconnect_google') : t('photos.connect_google'), () => act(source.id, "connect"), disabled, source.connected));
    card.append(heading, status, actions); container.append(card);
  }
}
async function refresh() {
  if (busy) return;
  try { render(await request("/status")); }
  catch (_) { message.textContent = t('photos.interrupted'); }
}
const result = new URLSearchParams(window.location.search).get("result");
if (result) window.history.replaceState({}, "", "/tv-photos/");
refresh().then(() => {
  if (result === "connection-failed") message.textContent = t('photos.connection_failed');
  if (result === "connected") message.textContent = t('photos.connected');
});
window.setInterval(refresh, 5000);
