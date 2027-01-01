
export async function printPageBlobs(title, items, scaleMode) {
  const stage = document.getElementById("yejian_print_stage");
  if (!stage) throw new Error("Missing print stage element");
  const prevTitle = document.title;
  const urls = [];
  const cleanup = () => {
    window.removeEventListener("afterprint", cleanup);
    document.title = prevTitle;
    stage.textContent = "";
    stage.removeAttribute("data-scale");
    for (const u of urls) URL.revokeObjectURL(u);
  };
  stage.textContent = "";
  stage.setAttribute("data-scale", scaleMode === "actual" ? "actual" : "fit");
  const imgs = [];
  for (let i = 0; i < items.length; i++) {
    const entry = items[i];
    const bytes = entry[0];
    const wPt = entry[1];
    const hPt = entry[2];
    const blob = new Blob([bytes], { type: "image/png" });
    const url = URL.createObjectURL(blob);
    urls.push(url);
    const wrap = document.createElement("div");
    wrap.className = "yejian-print-page";
    const img = document.createElement("img");
    img.src = url;
    img.alt = "";
    if (scaleMode === "actual") {
      img.style.width = `${wPt}pt`;
      img.style.height = `${hPt}pt`;
    }
    wrap.appendChild(img);
    stage.appendChild(wrap);
    imgs.push(img);
  }
  await Promise.all(imgs.map((img) => (img.decode ? img.decode().catch(() => {}) : Promise.resolve())));
  if (title) document.title = title;
  window.addEventListener("afterprint", cleanup, { once: true });
  setTimeout(cleanup, 120000);
  window.print();
}
