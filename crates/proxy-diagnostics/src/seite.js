"use strict";
// Nur Anzeige: örtliche Uhrzeit und Hinweise beim Zeigen. Keine Verbindung nach außen.
for (const e of document.querySelectorAll("time[data-us]")) {
  const d = new Date(Number(e.dataset.us) / 1000);
  e.title = e.textContent;
  e.textContent = e.dataset.tag
    ? d.toLocaleString("de-DE", { dateStyle: "medium", timeStyle: "medium" })
    : d.toLocaleTimeString("de-DE") + "," + String(d.getMilliseconds()).padStart(3, "0");
}
const hinweis = document.getElementById("hinweis");
function zeigen(text, x, y) {
  hinweis.textContent = text;
  hinweis.style.display = "block";
  const b = hinweis.getBoundingClientRect();
  hinweis.style.left = Math.max(4, Math.min(x + 14, innerWidth - b.width - 8)) + "px";
  hinweis.style.top = Math.max(4, y + b.height + 20 > innerHeight ? y - b.height - 10 : y + 14) + "px";
}
const weg = () => { hinweis.style.display = "none"; };
document.addEventListener("pointermove", (e) => {
  const reihe = e.target.closest && e.target.closest("svg[data-reihe]");
  if (reihe) return kreuz(reihe, e);
  const t = e.target.closest && e.target.closest("[data-t]");
  t ? zeigen(t.dataset.t, e.clientX, e.clientY) : weg();
});
document.addEventListener("focusin", (e) => {
  const t = e.target.closest("[data-t]");
  if (t) { const b = t.getBoundingClientRect(); zeigen(t.dataset.t, b.left, b.bottom); }
});
document.addEventListener("focusout", weg);
// Verlauf: senkrechte Linie an der nächsten Messung, ein Hinweis für alle Linien
function kreuz(svg, e) {
  const punkte = svg.punkte || (svg.punkte = JSON.parse(svg.dataset.reihe));
  const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(svg.getScreenCTM().inverse());
  let bester = null;
  for (const q of punkte) if (!bester || Math.abs(q[0] - p.x) < Math.abs(bester[0] - p.x)) bester = q;
  const l = svg.querySelector(".kreuz");
  if (!bester) return weg();
  l.setAttribute("x1", bester[0]); l.setAttribute("x2", bester[0]); l.removeAttribute("display");
  zeigen(new Date(bester[1] / 1000).toLocaleTimeString("de-DE") + "\n" + bester[2], e.clientX, e.clientY);
}
