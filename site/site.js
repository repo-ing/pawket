// Puts the download for the visitor's device first. The page is complete without this file.
(() => {
  const platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
  const isMac = /Mac/i.test(platform);
  const isIphone = /iPhone|iPad|iPod/.test(navigator.userAgent || "") || (isMac && navigator.maxTouchPoints > 1);
  const os = isIphone ? "iphone" : isMac ? "mac" : "windows";
  document.documentElement.dataset.os = os;
  document.querySelectorAll(".actions a").forEach((link) => {
    link.classList.toggle("primary", link.dataset.os === os);
  });
})();
