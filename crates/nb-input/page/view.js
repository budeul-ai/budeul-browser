// The tab itself: draws the pictures the daemon sends and turns what the person does on them
// into the acts of crates/nb-api/src/view.rs. Nothing here knows the network: app.js gets the
// acts in order and encrypts them.

const utf8 = new TextEncoder();
const BLOCK = 256;
/** Well inside the daemon's limit for one body, once it is encrypted and in base64. */
const MOST = 4096;
/** The most characters in one act. */
const TEXT = 500;
const KEYS = new Set([
  "Enter", "Tab", "Backspace", "Delete", "Escape", "ArrowUp", "ArrowDown", "ArrowLeft",
  "ArrowRight", "Home", "End", "PageUp", "PageDown",
]);

/** What is told of the tab, and its picture when there is a new one. */
export function readScene(buffer) {
  const length = new DataView(buffer).getUint32(0);
  const about = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 4, length)));
  const jpeg = new Uint8Array(buffer, 4 + length);
  return { about, jpeg: jpeg.length ? jpeg : null };
}

/** One message: JSON, then zeros up to a multiple of a block. */
export function packActs(seq, acts) {
  const bytes = utf8.encode(JSON.stringify({ seq, acts }));
  const plain = new Uint8Array(Math.ceil(bytes.length / BLOCK) * BLOCK);
  plain.set(bytes);
  bytes.fill(0);
  return plain;
}

/** Text in acts that each fit a message; a line break is the key it is typed with. */
export function textActs(text) {
  const acts = [];
  for (const [index, line] of text.split(/\r\n|\r|\n/).entries()) {
    if (index) acts.push({ do: "key", key: "Enter" });
    const chars = [...line];
    for (let at = 0; at < chars.length; at += TEXT) {
      acts.push({ do: "text", text: chars.slice(at, at + TEXT).join("") });
    }
  }
  return acts;
}

/** Where a point of the window is in the tab; beside the picture, the nearest edge of it. */
export function place(event, box, picture) {
  const along = (at, start, length, size) =>
    Math.round(Math.min(Math.max((at - start) / length, 0), 1) * size * 10) / 10;
  return {
    x: along(event.clientX, box.left, box.width, picture.width),
    y: along(event.clientY, box.top, box.height, picture.height),
  };
}

/** Adds an act to those that wait: the last of two moves counts, and turns of a wheel add up. */
export function queue(waiting, act) {
  const last = waiting.at(-1);
  if (act.do === "move" && last?.do === "move") waiting[waiting.length - 1] = act;
  else if (act.do === "wheel" && last?.do === "wheel") {
    waiting[waiting.length - 1] = { ...act, dx: last.dx + act.dx, dy: last.dy + act.dy };
  } else waiting.push(act);
}

/** The next acts that go in one message, taken from those that wait. */
export function take(waiting) {
  let size = 64;
  let count = 0;
  while (count < waiting.length && count < 32) {
    size += utf8.encode(JSON.stringify(waiting[count])).length + 1;
    if (count && size > MOST) break;
    count += 1;
  }
  return waiting.splice(0, count);
}

/**
 * The person's hands on the picture. `elements` are the canvas, the box that scrolls it and
 * the text field that takes the keys; `act` gets one act at a time.
 */
export function hands({ canvas, scroller, field, act }) {
  let picture = null;
  /** The press that is under way. */
  let press = null;
  let last = { x: 0, y: 0, at: 0, clicks: 0 };
  const point = (event) => place(event, canvas.getBoundingClientRect(), picture);

  const commit = () => {
    const text = field.value;
    field.value = "";
    field.classList.remove("composing");
    for (const one of textActs(text)) act(one);
  };
  const down = (at) => {
    const near = Math.abs(at.x - last.x) < 5 && Math.abs(at.y - last.y) < 5;
    const clicks = near && performance.now() - last.at < 400 ? Math.min(last.clicks + 1, 3) : 1;
    last = { ...at, at: performance.now(), clicks };
    act({ do: "press", ...at, clicks });
  };
  const up = (at) => act({ do: "release", ...at, clicks: last.clicks });

  canvas.addEventListener("pointerdown", (event) => {
    if (!picture || press || (event.pointerType === "mouse" && event.button !== 0)) return;
    event.preventDefault();
    canvas.setPointerCapture(event.pointerId);
    // What is still being composed belongs where the focus was.
    if (field.value) commit();
    // An input method shows its candidates at the field, so it goes where the text will.
    const box = scroller.getBoundingClientRect();
    field.style.left = `${Math.min(event.clientX - box.left + scroller.scrollLeft, canvas.clientWidth - 40)}px`;
    field.style.top = `${event.clientY - box.top + scroller.scrollTop}px`;
    const at = point(event);
    press = { id: event.pointerId, at, x: event.clientX, y: event.clientY, mode: "down" };
    if (event.pointerType === "touch") {
      // A finger scrolls; one that rests first drags, as for a puzzle with a slider.
      press.mode = "touch";
      press.timer = setTimeout(() => {
        press.mode = "down";
        down(press.at);
      }, 350);
    } else {
      field.focus({ preventScroll: true });
      down(at);
    }
  });
  canvas.addEventListener("pointermove", (event) => {
    if (!picture) return;
    if (!press) {
      if (event.pointerType === "mouse") act({ do: "move", ...point(event) });
      return;
    }
    if (event.pointerId !== press.id) return;
    if (press.mode === "down") return act({ do: "move", ...point(event) });
    const [dx, dy] = [event.clientX - press.x, event.clientY - press.y];
    if (press.mode === "touch" && Math.hypot(dx, dy) < 8) return;
    clearTimeout(press.timer);
    press.mode = "scroll";
    [press.x, press.y] = [event.clientX, event.clientY];
    // The larger picture moves first, and the tab with what is left.
    const { scrollLeft, scrollTop } = scroller;
    scroller.scrollBy(-dx, -dy);
    const left = [-dx - scroller.scrollLeft + scrollLeft, -dy - scroller.scrollTop + scrollTop];
    if (Math.hypot(...left) < 1) return;
    const scale = picture.width / canvas.clientWidth;
    act({ do: "wheel", ...press.at, dx: left[0] * scale, dy: left[1] * scale });
  });
  const end = (event) => {
    if (event.pointerId !== press?.id) return;
    const { mode, at, timer } = press;
    clearTimeout(timer);
    press = null;
    if (mode === "touch" && event.type === "pointerup") {
      down(at);
      up(at);
    } else if (mode === "down") up(point(event));
  };
  canvas.addEventListener("pointerup", end);
  canvas.addEventListener("pointercancel", end);
  canvas.addEventListener("contextmenu", (event) => event.preventDefault());
  canvas.addEventListener("wheel", (event) => {
    if (!picture) return;
    event.preventDefault();
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? picture.height : 1;
    act({ do: "wheel", ...point(event), dx: event.deltaX * unit, dy: event.deltaY * unit });
  }, { passive: false });

  field.addEventListener("keydown", (event) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.ctrlKey || event.metaKey || event.altKey || !KEYS.has(event.key)) return;
    event.preventDefault();
    act({ do: "key", key: event.key, shift: event.shiftKey });
  });
  field.addEventListener("input", (event) => {
    if (event.isComposing) return field.classList.add("composing");
    commit();
  });
  field.addEventListener("compositionend", commit);

  return {
    /** Draws `jpeg`, whose size in the tab is that of `about`. */
    async draw(about, jpeg) {
      const bitmap = await createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
      if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
      if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
      canvas.getContext("2d").drawImage(bitmap, 0, 0);
      bitmap.close();
      picture = about;
    },
    stop() {
      clearTimeout(press?.timer);
      press = null;
      picture = null;
      field.value = "";
      canvas.width = 0;
      canvas.height = 0;
    },
  };
}
