"use strict";
const button = document.getElementById("copy-install");
const status = document.getElementById("copy-status");
const command = document.getElementById("install-command");
if (button && status && command) {
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(command.innerText);
      status.textContent = "Installation commands copied.";
      button.textContent = "Copied";
      setTimeout(() => { button.textContent = "Copy"; }, 2500);
    } catch {
      const selection = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(command);
      selection.removeAllRanges();
      selection.addRange(range);
      status.textContent = "Commands selected. Copy using your keyboard or context menu.";
    }
  });
}
