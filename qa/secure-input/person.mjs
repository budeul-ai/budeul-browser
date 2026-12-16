// A person at a real browser: Chrome, without a window, driven over a pipe. Clicks and types
// where a person would; nothing is put into the page by script.

import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const FOUND = ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/chromium", "/usr/bin/google-chrome"];

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** Waits until `look` gives something truthy, and returns it. */
export async function until(what, look, seconds = 30) {
  const late = Date.now() + seconds * 1000;
  for (;;) {
    const found = await look();
    if (found) return found;
    if (Date.now() > late) throw new Error(`timed out waiting for ${what}`);
    await sleep(100);
  }
}

/** Where `look` finds something, once it is there twice in a row. */
async function atRest(what, look) {
  let before;
  return until(`${what} to rest`, async () => {
    const now = await look();
    const rests = now && before && now.x === before.x && now.y === before.y;
    before = now;
    return rests && now;
  });
}

export async function startPerson() {
  const chrome = process.env.BUDEUL_BROWSER_TEST_CHROME ?? FOUND.find(existsSync);
  if (!chrome) throw new Error("set BUDEUL_BROWSER_TEST_CHROME to a Chromium or Chrome");
  const profile = await mkdtemp(join(tmpdir(), "nb-person-"));
  const child = spawn(chrome, [
    "--headless=new", "--remote-debugging-pipe", "--no-first-run", "--no-default-browser-check",
    "--password-store=basic", "--use-mock-keychain", "--force-device-scale-factor=2",
    // A window is drawn also while another one, or a locked screen, covers it.
    "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding", "--disable-background-timer-throttling",
    `--user-data-dir=${profile}`, "about:blank",
  ], { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  const [, , , input, output] = child.stdio;
  const waiting = new Map();
  const hearing = new Set();
  let last = 0;
  let rest = Buffer.alloc(0);
  output.on("data", (chunk) => {
    rest = Buffer.concat([rest, chunk]);
    for (let end = rest.indexOf(0); end >= 0; end = rest.indexOf(0)) {
      const message = JSON.parse(rest.subarray(0, end).toString());
      rest = rest.subarray(end + 1);
      if (message.id) {
        const { done, failed } = waiting.get(message.id);
        waiting.delete(message.id);
        if (message.error) failed(new Error(message.error.message));
        else done(message.result);
      } else {
        hearing.forEach((hear) => hear(message));
      }
    }
  });
  const send = (method, params = {}, sessionId) => new Promise((done, failed) => {
    last += 1;
    const late = setTimeout(() => failed(new Error(`${method} had no answer`)), 15_000);
    waiting.set(last, { done: (result) => { clearTimeout(late); done(result); }, failed });
    input.write(`${JSON.stringify({ id: last, method, params, sessionId })}\0`);
  });

  /** A window of its own, `width` wide: a tab that was behind another loses the clicks in its frames. */
  async function open(url, { width = 900, height = 900, phone = false } = {}) {
    const { targetId } = await send("Target.createTarget", { url: "about:blank", newWindow: true });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    const frames = new Map();
    const requests = [];
    const hear = ({ method, params, sessionId: from }) => {
      if (method === "Target.attachedToTarget" && from === sessionId) {
        frames.set(params.sessionId, params.targetInfo);
        send("Network.enable", {}, params.sessionId).catch(() => {});
      }
      else if (method === "Target.detachedFromTarget") frames.delete(params.sessionId);
      else if (method === "Network.requestWillBeSent" && (from === sessionId || frames.has(from))) requests.push(params.request);
    };
    hearing.add(hear);
    const here = (method, params) => send(method, params, sessionId);
    await here("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: false, flatten: true });
    await here("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 0, mobile: false });
    if (phone) await here("Emulation.setTouchEmulationEnabled", { enabled: true });
    await here("Network.enable");
    await here("Page.navigate", { url });

    const evaluate = async (expression, session = sessionId) => {
      const { result, exceptionDetails } = await send("Runtime.evaluate",
        { expression, awaitPromise: true, returnByValue: true }, session);
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
      return result.value;
    };
    /** The session of the input area's own process, when there is one. */
    const inner = () => [...frames].filter(([, info]) => info.type === "iframe").map(([id]) => id).at(-1);
    const within = async (expression) => {
      const session = inner();
      return session ? evaluate(expression, session).catch(() => undefined) : undefined;
    };

    async function clickAt({ x, y }) {
      await here("Page.bringToFront");
      for (const type of ["mousePressed", "mouseReleased"]) {
        await here("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
      }
    }
    const middle = (find, scroll = true) => `(() => {
      const found = ${find};
      if (!found || !found.checkVisibility() || found.disabled) return null;
      if (${scroll}) found.scrollIntoView({ block: "center" });
      const { x, y, width, height } = found.getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2 };
    })()`;
    /** Where a point of the input area is in the window, which scrolls to it if it must. */
    const onPage = (at) => evaluate(`(() => { const f = [...document.querySelectorAll("iframe")].at(-1);
      const y = () => f.getBoundingClientRect().y + ${at.y};
      if (y() < 20 || y() > innerHeight - 20) scrollBy(0, y() - innerHeight / 2);
      return { x: f.getBoundingClientRect().x + ${at.x}, y: y() }; })()`);
    const button = (words) => `[...document.querySelectorAll("button")].find((b) => b.textContent.trim() === ${JSON.stringify(words)} && b.checkVisibility())`;

    const tab = {
      requests,
      evaluate,
      within,
      /** The text a person sees in the input area. */
      area: () => within("document.body.innerText"),
      async click(words) {
        await clickAt(await until(`the button ${words}`, () => evaluate(middle(button(words)))));
      },
      /** Clicks inside the input area: a position on the page, as the hand would, once it rests. */
      async clickWithin(find) {
        await clickAt(await atRest(find, async () => {
          // The frame is as high as its page, and only the page around it scrolls.
          const at = await within(middle(find, false));
          return at && onPage(at);
        }));
      },
      async typeInto(id, words) {
        const focused = () => within(`document.activeElement?.id === "${id}" && document.hasFocus()`);
        await until(`the focus in ${id}`, async () => {
          await tab.clickWithin(`document.getElementById("${id}")`);
          await sleep(100);
          return focused();
        });
        await within(`document.activeElement.select()`);
        await here("Input.insertText", { text: words });
      },
      press: (words) => tab.clickWithin(button(words)),
      /** Clicks on the picture of the tab, at a point of the tab. */
      clickPicture: async (x, y) => clickAt(await tab.onPicture(x, y)),
      /** Where a point of the tab is on the page, once the picture rests. */
      onPicture: (x, y) => atRest("the picture", async () => {
        const at = await within(`(() => { const c = document.getElementById("picture");
          const { x, y, width } = c.getBoundingClientRect(); const scale = width / 1280;
          return c.checkVisibility() && c.getAttribute("aria-busy") === "false" && { x: x + ${x} * scale, y: y + ${y} * scale }; })()`);
        return at && onPage(at);
      }),
      /** A finger on the picture: down at the first point, over the others, and up. */
      async finger(points, { rest = 0 } = {}) {
        const { x, y } = await tab.onPicture(...points[0]);
        const scale = await within(`document.getElementById("picture").getBoundingClientRect().width / 1280`);
        const touch = (type, touchPoints) => here("Input.dispatchTouchEvent", { type, touchPoints });
        await touch("touchStart", [{ x, y }]);
        await sleep(rest);
        for (const [toX, toY] of points.slice(1)) {
          await touch("touchMove", [{ x: x + (toX - points[0][0]) * scale, y: y + (toY - points[0][1]) * scale }]);
          await sleep(30);
        }
        await touch("touchEnd", []);
      },
      /** The colour of the picture at a point of the tab, as `[red, green, blue]`. */
      colour: (x, y) => within(`(() => { const c = document.getElementById("picture");
        const scale = c.width / 1280;
        return [...c.getContext("2d").getImageData(${x} * scale, ${y} * scale, 1, 1).data].slice(0, 3); })()`),
      /** Types Korean as an input method does: each syllable grows before it is there. */
      async compose(words) {
        for (const syllable of words) {
          const first = String.fromCharCode(syllable.charCodeAt(0) - ((syllable.charCodeAt(0) - 0xac00) % 28));
          for (const text of new Set([first, syllable])) {
            await here("Input.imeSetComposition", { text, selectionStart: 1, selectionEnd: 1 });
          }
          await here("Input.insertText", { text: syllable });
        }
      },
      async key(name, code) {
        for (const type of ["rawKeyDown", "keyUp"]) {
          await here("Input.dispatchKeyEvent", { type, key: name, code: name, windowsVirtualKeyCode: code });
        }
      },
      type: (text) => here("Input.insertText", { text }),
      async picture(path) {
        const { data } = await here("Page.captureScreenshot", { format: "png" });
        await writeFile(path, Buffer.from(data, "base64"));
      },
      /** Puts the window away, or brings it back. */
      async minimize(away) {
        const { windowId } = await send("Browser.getWindowForTarget", { targetId });
        await send("Browser.setWindowBounds", { windowId, bounds: { windowState: away ? "minimized" : "normal" } });
      },
      dark: () => here("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] }),
      async close() {
        hearing.delete(hear);
        await send("Target.closeTarget", { targetId });
      },
    };
    return tab;
  }

  return {
    open,
    async close() {
      child.kill();
      await new Promise((done) => (child.exitCode === null && child.signalCode === null ? child.once("exit", done) : done()));
      await rm(profile, { recursive: true, force: true, maxRetries: 5 });
    },
  };
}
