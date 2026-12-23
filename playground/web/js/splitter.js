// A separator that the pointer and the arrow keys move. `get` and `set` use percent.
export function splitter(box, { get, set, reset, axis, end }) {
  const across = axis === "x";
  const show = () => box.setAttribute("aria-valuenow", Math.round(get()));
  const move = (value) => {
    set(Math.min(100, Math.max(0, value)));
    show();
  };
  box.setAttribute("aria-valuemin", 0);
  box.setAttribute("aria-valuemax", 100);
  box.addEventListener("pointerdown", (event) => {
    if (event.button) return;
    event.preventDefault();
    box.focus({ preventScroll: true });
    box.setPointerCapture(event.pointerId);
    const size = () => (across ? innerWidth : innerHeight) / 100;
    const from = across ? event.clientX : event.clientY;
    const start = get();
    const drag = (e) => move(start + ((across ? e.clientX : e.clientY) - from) / size());
    box.addEventListener("pointermove", drag);
    box.addEventListener("lostpointercapture", () => {
      box.removeEventListener("pointermove", drag);
      end();
    }, { once: true });
  });
  box.addEventListener("dblclick", () => {
    reset();
    end();
    show();
  });
  box.addEventListener("keydown", (event) => {
    const step = { ArrowLeft: -2, ArrowUp: -2, ArrowRight: 2, ArrowDown: 2, Home: -100, End: 100 }[event.key];
    if (!step || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    move(get() + step);
    end();
  });
  show();
}
