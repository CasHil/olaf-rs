// The phone menu of the header (olaf_demo.css), as on blog.cashil.dev. The class has-menu hides
// the links behind the button, so a page without JavaScript keeps them visible.
(() => {
  const header = document.querySelector(".top");
  const button = header?.querySelector(".menu-btn");
  if (!button) return;
  const label = button.querySelector(".menu-label");
  const isOpen = () => button.getAttribute("aria-expanded") === "true";
  const set = (open) => {
    header.classList.toggle("is-open", open);
    button.setAttribute("aria-expanded", String(open));
    label.textContent = open ? "Close" : "Menu";
  };
  header.classList.add("has-menu");
  button.addEventListener("click", () => set(!isOpen()));
  document.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || !isOpen()) return;
    set(false);
    button.focus();
  });
  for (const link of header.querySelectorAll(".top-nav a")) link.addEventListener("click", () => set(false));
  addEventListener("pageshow", () => set(false));
})();
