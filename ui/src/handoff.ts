import { api, errorMessage } from "./api.ts";

export function showAccess(bundle: string, macOS: boolean): void {
  const dialog = document.createElement("dialog");
  dialog.setAttribute("aria-labelledby", "access-handoff-title");
  dialog.innerHTML = `<h2 id="access-handoff-title">Device access file</h2>
    <p>Send this file privately to the recipient whose device you confirmed.</p>
    <button data-handoff="save">Save as .access</button>
    ${macOS ? '<button data-handoff="share">Share…</button>' : ""}
    <p role="status"></p>
    <form method="dialog"><button>Close</button></form>`;
  dialog.addEventListener("click", event => {
    const button = (event.target as Element).closest<HTMLButtonElement>("button[data-handoff]");
    if (!button || button.disabled) return;
    button.disabled = true;
    const feedback = dialog.querySelector('[role="status"]')!;
    void (async () => {
      if (button.dataset.handoff === "share") {
        await api.showAccessShareMenu(bundle);
      } else if (macOS) {
        if (await api.saveAccessFile(bundle)) feedback.textContent = "Saved the device access file.";
      } else {
        const url = URL.createObjectURL(new Blob([Uint8Array.from(atob(bundle), c => c.charCodeAt(0))]));
        const link = document.createElement("a");
        link.href = url;
        link.download = "hellas.access";
        dialog.append(link);
        link.click();
        link.remove();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
      }
    })().catch(cause => { feedback.textContent = errorMessage(cause); })
      .finally(() => { button.disabled = false; });
  });
  document.body.append(dialog);
  dialog.addEventListener("close", () => dialog.remove(), { once: true });
  dialog.showModal();
}


// One access file can carry up to 16 signed offers of 256 KiB each plus metadata.
export async function encodeAccessFile(file: File): Promise<string> {
  if (file.size > 4 * 1024 * 1024 + 1024) throw new Error("The .access file exceeds the supported size limit.");
  const bytes = new Uint8Array(await file.arrayBuffer());
  let bundle = "";
  // Use a multiple of three so base64 padding occurs only in the final chunk.
  for (let offset = 0; offset < bytes.length; offset += 24576) {
    bundle += btoa(String.fromCharCode(...bytes.subarray(offset, offset + 24576)));
  }
  return bundle;
}
