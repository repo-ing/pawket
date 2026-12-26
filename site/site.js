// Puts the download for the visitor's device first. The page is complete without this file.
(() => {
  const platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
  const isMac = /Mac/i.test(platform);
  const isPhone = /iPhone|iPad|iPod|Android/.test(navigator.userAgent || "") || (isMac && navigator.maxTouchPoints > 1);
  const os = isPhone ? "phone" : isMac ? "mac" : "windows";
  document.documentElement.dataset.os = os;
  document.querySelectorAll(".actions a").forEach((link) => {
    link.classList.toggle("primary", link.dataset.os === os);
  });
})();
