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

  // Holiday snow (December; revert after New Year). On unless the visitor
  // turned it off or asked for reduced motion, which also hides the toggle.
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  const snowButton = document.querySelector("[data-set-snow]");
  let snowOff = false;
  try { snowOff = localStorage.getItem("fidget.snow") === "off"; } catch {}
  const flakes = document.body.appendChild(document.createElement("div"));
  flakes.className = "k3-snow";
  flakes.setAttribute("aria-hidden", "true");
  for (let i = 0; i < 32; i++) {
    const flake = flakes.appendChild(document.createElement("i"));
    const size = 3 + Math.random() * 4;
    flake.style.cssText = `left:${Math.random() * 100}%;width:${size}px;height:${size}px;opacity:${0.5 + Math.random() * 0.5};`
      + `animation-duration:${9 + Math.random() * 7}s;animation-delay:${-Math.random() * 16}s;--dx:${(Math.random() - 0.5) * 60}px`;
  }
  const syncSnow = () => {
    const on = !snowOff && !still.matches;
    root.dataset.snow = on ? "on" : "off";
    // The Christmas hero banner shows while the snow is on.
    const banner = document.querySelector(".hero-banner");
    for (const el of banner ? [banner, ...banner.parentElement.querySelectorAll("source")] : []) {
      const attr = el === banner ? "src" : "srcset";
      el.setAttribute(attr, el.getAttribute(attr).replace(/hero-banner-(xmas-)?/, on ? "hero-banner-xmas-" : "hero-banner-"));
    }
    const brand = document.querySelector(".site-brand img");
    if (brand) {
      if (!brand.dataset.idle) brand.dataset.idle = brand.getAttribute("src");
      brand.setAttribute("src", on ? "fidget-icon-xmas.png" : brand.dataset.idle);
    }
    if (snowButton) {
      snowButton.setAttribute("aria-pressed", String(on));
      snowButton.parentElement.hidden = still.matches;
    }
  };
  snowButton?.addEventListener("click", () => {
    snowOff = !snowOff;
    store("fidget.snow", snowOff ? "off" : "on");
    syncHoliday();
  });
  // Holiday jingle bells (December; revert after New Year). The video has no
  // src until the bell is clicked, then plays once over the banner.
  const bell = document.querySelector(".k3-bell");
  let video = null;
  const stopVideo = () => {
    if (!video) return;
    video.pause();
    video.parentElement.classList.remove("playing");
  };
  if (bell && document.querySelector(".k3-banner")) {
    bell.addEventListener("click", () => {
      if (video && !video.paused) return stopVideo();
      if (!video) {
        // Created on the first click so the page ships no <video> before then.
        const banner = document.querySelector(".k3-banner");
        video = banner.appendChild(document.createElement("video"));
        video.className = "k3-banner-video";
        video.preload = "none";
        video.playsInline = true;
        video.setAttribute("aria-hidden", "true");
        video.addEventListener("playing", () => banner.classList.add("playing"));
        video.addEventListener("ended", stopVideo);
      }
      const size = matchMedia("(max-width: 760px)").matches ? "mobile" : "desktop";
      video.src = "hero-banner-xmas-" + size + ".mp4";
      video.muted = false;
      video.play().catch(stopVideo);
    });
  }
  const syncHoliday = () => {
    syncSnow();
    if (root.dataset.snow !== "on") stopVideo();
  };
  still.addEventListener("change", syncHoliday);
  syncHoliday();

  // The perched Buddy Bot's Santa hat follows its sit loop, which bobs the
  // head down by 0, 1, 2, 2 px over its four frames.
  const hero = document.getElementById("hero-sprite");
  const hat = hero?.parentElement.querySelector(".k3-santa");
  if (hat) {
    const follow = () => {
      const frame = Number(hero.getAttribute("src").match(/sit-(\d)/)?.[1] ?? 0);
      const bob = "0 " + ([0, 1, 2, 2][frame] ?? 0) + "px";
      hat.style.translate = bob;
    };
    new MutationObserver(follow).observe(hero, { attributeFilter: ["src"] });
    follow();
  }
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
