"use strict";
// The only script of the home page: sends the file to import, with the CSRF token in a header. Everything else is plain forms.
const send = document.getElementById("import-send");
if (send) {
  send.addEventListener("click", async () => {
    const say = (text) => { document.getElementById("import-said").textContent = text; };
    const file = document.getElementById("import-file").files[0];
    if (!file) return say("Choose a .inkboard file first.");
    if (file.size > Number(send.dataset.max)) return say("The file is too large.");
    const name = document.getElementById("import-name").value || file.name.replace(/\.inkboard$/i, "");
    send.disabled = true;
    say("Sending...");
    try {
      const reply = await fetch("/import", {
        method: "POST",
        credentials: "same-origin",
        headers: { "X-CSRF-Token": send.dataset.csrf, "X-Board-Name": encodeURIComponent(name), "Content-Type": "application/octet-stream" },
        body: file,
      });
      if (reply.ok) return location.assign("/");
      const plain = (reply.headers.get("Content-Type") || "").startsWith("text/plain");
      say(plain ? await reply.text() : "Refused (" + reply.status + "). Reload the page and log in again.");
    } catch (e) {
      say("The file could not be sent.");
    }
    send.disabled = false;
  });
}
