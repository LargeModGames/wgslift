// Runs before the first paint: the look that the user chose and the recorded picture.
{
  let look = {};
  try {
    look = JSON.parse(localStorage.getItem("wgslift:look")) ?? {};
  } catch { /* No storage, or not ours. */ }
  const root = document.documentElement;
  if (look.theme === "light") root.dataset.theme = "light";
  root.classList.toggle("compare", look.layout === "compare"
    && !matchMedia("(max-width: 899px), (max-width: 1000px) and (max-height: 500px)").matches);

  // This event comes before the modules run.
  document.addEventListener("readystatechange", () => {
    const [, id = "black-hole"] = /^#(?:e|example)=([\w-]+)$/.exec(location.hash) ?? [];
    if (/^#(s|shader|own)\b|&d=/.test(location.hash)) return;
    const poster = document.getElementById("poster");
    poster.src = `examples/${id}/poster.webp`;
    poster.hidden = false;
    poster.onerror = () => (poster.hidden = true);
  }, { once: true });
}
