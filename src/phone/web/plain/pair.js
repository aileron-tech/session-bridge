// The pairing page of no-certificate mode (REQ-047): reads the code and the
// laptop's fingerprint from the QR code's fragment (never sent), asks for
// this phone's name, pairs, and opens the app once the laptop accepted it.
import { browserClient } from "./plain.js";

const $ = (id) => document.getElementById(id);
const fragment = new URLSearchParams(location.hash.slice(1));
const code = fragment.get("c") || "";
const fingerprint = fragment.get("k") || "";
// The code leaves the address bar and the history at once.
history.replaceState(null, "", location.pathname);

function state(text) { $("pair-state").textContent = text; }
function fail(error) {
  state("Not paired.");
  $("pair-check").hidden = true;
  $("error").textContent = error.message;
  $("error").hidden = false;
}
const grouped = (text) => text.match(/.{1,4}/g).join(" ");

async function run(name) {
  $("pair-form").hidden = true;
  $("pair-elsewhere").hidden = true;
  $("pair-link-text").value = "";
  $("error").hidden = true;
  state("Checking the laptop and the code...");
  await browserClient().pair({
    code,
    fingerprint,
    name,
    onPending(id) {
      $("pair-phone-id").textContent = grouped(id);
      $("pair-check").hidden = false;
      state("Accept this phone on the laptop now. Waiting...");
    },
  });
  $("pair-check").hidden = true;
  state(`Paired as ${name}. Opening the app...`);
  $("pair-open").hidden = false;
  location.replace("/");
}

if (!code || !fingerprint) {
  fail(new Error("Open this page from the QR code on the laptop: admin page, Peers, Phone access, Pair a phone."));
} else {
  $("pair-form").hidden = false;
  $("pair-name").focus();
  // The link for a Home Screen app, which cannot open the QR code itself.
  const standalone = window.matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;
  if (!standalone) {
    $("pair-link-text").value = `${location.origin}/pair#c=${code}&k=${fingerprint}`;
    $("pair-elsewhere").hidden = false;
  }
  $("pair-form").addEventListener("submit", (event) => {
    event.preventDefault();
    run($("pair-name").value.trim()).catch(fail);
  });
}
