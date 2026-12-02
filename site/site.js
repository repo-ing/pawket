// Progressive polish only: the page is complete without this file.
(() => {
  const root = document.documentElement;
  const REVEAL_STAGGER_MS = 70;

  // Highlight the download that matches the visitor's device.
  const detectOs = () => {
    const platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
    const agent = navigator.userAgent || "";
    if (/iPhone|iPad|iPod/.test(agent)) return "iphone";
    if (/Mac/i.test(platform)) return navigator.maxTouchPoints > 1 ? "iphone" : "mac";
    return "windows";
  };
  const os = detectOs();
  document.querySelectorAll(".actions").forEach((group) => {
    group.querySelectorAll("a").forEach((link) => {
      link.classList.toggle("primary", link.dataset.os === os);
    });
  });

  // Reveal sections as they scroll into view.
  const targets = [...document.querySelectorAll(".reveal")];
  if ("IntersectionObserver" in window && targets.length) {
    root.classList.add("js");
    const observer = new IntersectionObserver((entries) => {
      entries
        .filter((entry) => entry.isIntersecting)
        .forEach((entry, index) => {
          entry.target.style.transitionDelay = `${index * REVEAL_STAGGER_MS}ms`;
          entry.target.classList.add("in");
          observer.unobserve(entry.target);
        });
    }, { rootMargin: "0px 0px -8% 0px", threshold: 0.12 });
    targets.forEach((target) => observer.observe(target));
  }

  // Soft violet light that follows the pointer across cards.
  if (window.matchMedia("(hover: hover)").matches) {
    document.querySelectorAll(".card").forEach((card) => {
      card.addEventListener("pointermove", (event) => {
        const box = card.getBoundingClientRect();
        card.style.setProperty("--mx", `${event.clientX - box.left}px`);
        card.style.setProperty("--my", `${event.clientY - box.top}px`);
      });
    });
  }
})();
