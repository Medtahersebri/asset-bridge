document.addEventListener("DOMContentLoaded", () => {
  // Add copy buttons to all code blocks
  document.querySelectorAll(".code-block").forEach((block) => {
    const pre = block.querySelector("pre");
    if (!pre) return;
    const btn = document.createElement("button");
    btn.className = "copy-btn";
    btn.type = "button";
    btn.textContent = "Copy";
    btn.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(pre.innerText);
        btn.textContent = "Copied";
        setTimeout(() => (btn.textContent = "Copy"), 1500);
      } catch {
        btn.textContent = "Failed";
      }
    });
    block.appendChild(btn);
  });

  // Docs sidebar search filter
  const search = document.getElementById("docs-search");
  if (search) {
    const links = Array.from(document.querySelectorAll(".docs-nav a"));
    search.addEventListener("input", () => {
      const q = search.value.trim().toLowerCase();
      links.forEach((a) => {
        const match = !q || a.textContent.toLowerCase().includes(q);
        a.style.display = match ? "block" : "none";
      });
    });
  }
});
