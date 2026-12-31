(() => {
  const header = document.querySelector(".top");
  const button = header?.querySelector<HTMLElement>(".menu-btn");
  const label = button?.querySelector(".menu-label");
  if (!header || !button || !label) return;
  const isOpen = () => button.getAttribute("aria-expanded") === "true";
  const set = (open: boolean) => {
    header.classList.toggle("is-open", open);
    button.setAttribute("aria-expanded", String(open));
    label.textContent = open ? "Close" : "Menu";
  };
  header.classList.add("has-menu");
  button.addEventListener("click", () => set(!isOpen()));
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !isOpen()) return;
    set(false);
    button.focus();
  });
  const pages = [...header.querySelectorAll<HTMLElement>(".top-nav a:has(.menu-name)")];
  const here = pages.find((page) => page.hasAttribute("aria-current"));
  const moveTabTo = (target: HTMLElement | undefined) => {
    for (const page of pages) {
      page.toggleAttribute("data-tapped", page === target && page !== here);
      page.removeAttribute("aria-current");
    }
    target?.setAttribute("aria-current", "page");
  };
  for (const page of pages) {
    page.addEventListener("click", (event) => {
      const opensHere = event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;
      if (isOpen() && opensHere) moveTabTo(page);
    });
  }
  header.addEventListener("focusout", (event) => {
    const next = (event as FocusEvent).relatedTarget;
    if (next instanceof Node && !header.contains(next)) set(false);
  });
  addEventListener("pageshow", () => {
    set(false);
    moveTabTo(here);
  });
})();
