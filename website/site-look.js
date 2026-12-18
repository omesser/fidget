// Shared Retro/Modern and Light/Dark toggle controls (#2386).
// The inline <head> script sets data-era and data-theme before CSS paints;
// this wires the nav toggles, OS-scheme updates, and bfcache (pageshow) sync.
(function () {
  const root = document.documentElement;
  const applyLook = () => {
    if (typeof window.fidgetLook === "function") {
      window.fidgetLook();
      return;
    }
    const query = new URLSearchParams(location.search);
    let saved = {};
    try { saved = { era: localStorage.getItem("fidget.era"), theme: localStorage.getItem("fidget.theme") }; } catch {}
    const era = query.get("era") || saved.era || "modern";
    const theme = query.get("theme") || saved.theme || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    root.dataset.era = era === "retro" ? "retro" : "modern";
    root.dataset.theme = theme === "dark" ? "dark" : "light";
    root.style.colorScheme = root.dataset.theme;
  };
  const store = (key, value) => {
    try { localStorage.setItem(key, value); } catch { /* Storage is off: the choice lasts this page. */ }
  };
  const eras = () => document.querySelectorAll("[data-set-era]");
  const themes = () => document.querySelectorAll("[data-set-theme]");
  const sync = () => {
    for (const b of eras()) b.setAttribute("aria-pressed", String(b.dataset.setEra === root.dataset.era));
    for (const b of themes()) b.setAttribute("aria-pressed", String(b.dataset.setTheme === root.dataset.theme));
    root.style.colorScheme = root.dataset.theme;
  };
  for (const b of eras()) {
    b.addEventListener("click", () => {
      root.dataset.era = b.dataset.setEra;
      store("fidget.era", b.dataset.setEra);
      sync();
      document.dispatchEvent(new Event("fidget-look"));
    });
  }
  for (const b of themes()) {
    b.addEventListener("click", () => {
      root.dataset.theme = b.dataset.setTheme;
      store("fidget.theme", b.dataset.setTheme);
      sync();
      document.dispatchEvent(new Event("fidget-look"));
    });
  }
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
    applyLook();
    sync();
    document.dispatchEvent(new Event("fidget-look"));
  });
  addEventListener("pageshow", () => {
    applyLook();
    sync();
    document.dispatchEvent(new Event("fidget-look"));
  });
  sync();
  // Sticky bars and scroll margins sit under the upper bar at --site-nav-h.
  // On a phone the bar grows to hold the wrapped toggles, and Retro's toggles
  // are shorter than Modern's, so follow the bar's measured height.
  const nav = document.querySelector(".site-nav");
  if (nav) {
    const fitNav = () => root.style.setProperty("--site-nav-h", nav.getBoundingClientRect().height + "px");
    new ResizeObserver(fitNav).observe(nav);
    fitNav();
  }
})();
