import init, { start } from "./pkg/pawket_browser.js";

await init();
// A share sheet or the desktop app opens "/?url=…" (or puts the link in
// text or title). Rust finds the link; the address is cleaned so a reload
// doesn't look it up again.
const params = new URLSearchParams(location.search);
const shared = ["url", "text", "title"].map(name => params.get(name) ?? "").join(" ").trim();
if (shared) history.replaceState(null, "", "/");
start("web", shared, shared !== "");

const folderName = document.querySelector("#folder-name");
const folderStatus = document.querySelector("#folder-status");
const folderButtons = document.querySelectorAll(".save-folder button");
async function folderAction(action) {
  folderButtons.forEach(button => button.disabled = true);
  try {
    const response = await fetch("/v1/folder/" + action, {method:"POST",
      headers:{"X-Pawket-Token":document.querySelector('meta[name="pawket-token"]').content}});
    const data = await response.json();
    if (!response.ok) throw Error(data.error?.message || "Could not access the folder.");
    folderName.textContent = data.path.split(/[/\\]/).filter(Boolean).slice(-2).join("/");
    document.querySelector("#choose-folder").title = `Change folder (${data.path})`;
    folderStatus.textContent = "";
    if (action === "choose") document.dispatchEvent(new Event("pawket-folder"));
  } catch (error) { folderStatus.textContent = error.message; }
  finally { folderButtons.forEach(button => button.disabled = false); }
}
document.querySelector("#choose-folder").onclick = () => folderAction("choose");
document.querySelector("#open-folder").onclick = () => folderAction("open");
folderAction("status");
