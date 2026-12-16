// The input page. It lives in an iframe of a chat app on another origin. The app hands it a
// ticket with postMessage; everything else goes between this page and its own origin. What is
// typed leaves this file only encrypted, and nothing is stored.

import { fromBase64, pack, seal } from "./seal.js";
import { hands, packActs, queue, readScene, take } from "./view.js";

const $ = (id) => document.getElementById(id);
const CHANNEL = "budeul-input";
/** The session's secret, its public key, and the app's origin. */
let session = null;
/** The last screen: its bytes as they came, and what they say. */
let seen = null;
let active = false;
let parentOrigin = null;
/** The last scene of the tab: what is told of it, while it is shown. */
let scene = null;
/** What the person did in the tab and has not gone out, and the number of the last message. */
let waiting = [];
let sending = false;
let acted = 0;
/** The tab was shown: what went into it directly is not the daemon's to clear. */
let viewed = false;

const NOTES = {
  again: "사이트가 로그인 화면을 다시 보여줬어요. 확인하고 다시 입력해 주세요.",
  unsent: "사이트 화면이 바뀌어 보내지 않았어요. 다시 입력해 주세요.",
  busy: "에이전트가 하던 일을 마치는 중이라 보내지 않았어요. 잠시 뒤 다시 눌러 주세요.",
};
const ENDS = {
  left_login_page: ["입력이 끝났어요", "에이전트가 이어서 일해요."],
  still_on_login_page: ["로그인하지 못했어요", "사이트가 계속 로그인 화면을 보여줘요. 대화로 돌아가 주세요."],
  done: ["에이전트에게 돌려줬어요", "에이전트가 화면을 확인하고 이어서 일해요."],
  unknown: ["로그인됐는지 확인하지 못했어요", "사이트가 다른 화면을 보여줘요. 에이전트가 그 화면을 확인해요."],
  closed: ["그만뒀어요", "넣은 값은 지웠어요."],
  expired: ["시간이 지나 닫았어요", "넣은 값은 지웠어요. 필요하면 대화에서 다시 요청해 주세요."],
  failed: ["안전하게 마치지 못했어요", "브라우저의 이 작업 공간을 닫았어요."],
};
const LEFT = "사이트 화면에 직접 넣은 값은 그대로 남아 있을 수 있어요.";
const GONE = ["이 입력은 닫혔어요", "다른 곳에서 열었거나 요청이 끝났어요. 대화에서 다시 확인해 주세요."];

function tell(event, more = {}) {
  // Before the app has spoken its origin is not known; what is sent then is only "ready".
  parent.postMessage({ type: CHANNEL, event, ...more }, parentOrigin ?? "*");
}

async function call(path, options = {}) {
  const headers = { ...options.headers };
  if (session) headers.Authorization = `Bearer ${session.secret}`;
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, {
    ...options,
    headers,
    credentials: "omit",
    cache: "no-store",
    redirect: "error",
  });
  if (response.ok) return response;
  const { error } = await response.json().catch(() => ({}));
  throw Object.assign(new Error(error ?? "failed"), { refused: error ?? "failed" });
}

function text(element, words) {
  element.textContent = words ?? "";
  element.hidden = !words;
}

function forget() {
  $("password").value = "";
  $("digits").value = "";
  $("password").type = "password";
  $("reveal").textContent = "보기";
  $("reveal").setAttribute("aria-pressed", "false");
}

function ended([title, message], how) {
  if (viewed && (how === "closed" || how === "expired")) message = LEFT;
  forget();
  leaveTab();
  $("username").value = "";
  session = null;
  $("login").hidden = true;
  $("code").hidden = true;
  $("stop").hidden = true;
  $("privacy").hidden = true;
  text($("note"), null);
  $("title").textContent = title;
  text($("message"), message);
  tell("ended", { how });
}

function render(screen) {
  if (screen.kind === "ended") return ended(ENDS[screen.how] ?? GONE, screen.how);
  const input = screen.kind === "login" || screen.kind === "code";
  text($("site"), screen.site);
  text($("note"), input && screen.note ? NOTES[screen.note] : null);
  if (screen.kind !== "view") leaveTab();
  $("login").hidden = screen.kind !== "login";
  $("code").hidden = screen.kind !== "code";
  $("stop").hidden = false;
  $("privacy").hidden = !input;
  if (screen.kind === "login") {
    $("title").textContent = `${screen.name} 로그인`;
    text($("message"), null);
    ($("username").value ? $("password") : $("username")).focus();
  } else if (screen.kind === "code") {
    $("title").textContent = `${screen.name} 인증번호`;
    text($("message"), null);
    $("digits").focus();
  } else if (screen.kind === "approve") {
    $("title").textContent = "휴대폰에서 승인해 주세요";
    text($("message"), `${screen.name}이(가) 휴대폰 승인을 기다리고 있어요. 승인하면 자동으로 넘어가요.`);
  } else if (screen.kind === "view") {
    $("title").textContent = "사이트 화면에서 직접 확인해 주세요";
    text($("message"), null);
    showTab();
  } else if (!screen.version) {
    $("title").textContent = "사이트 화면을 여는 중이에요";
    text($("message"), null);
  } else {
    $("title").textContent = "사이트에 전달하고 있어요";
    text($("message"), "사이트의 답을 기다리고 있어요. 창을 닫지 마세요.");
  }
  if (input && screen.tries_left === 1 && screen.note === "again") {
    $("note").textContent += " 마지막 기회예요.";
  }
}

async function follow() {
  let failures = 0;
  while (session) {
    const mine = session;
    const query = new URLSearchParams();
    if (seen) query.set("seen", seen.screen.version);
    if (active) query.set("active", "1");
    active = false;
    try {
      const response = await call(`state?${query}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (session !== mine) return;
      failures = 0;
      const screen = JSON.parse(new TextDecoder().decode(bytes));
      if (seen?.screen.version === screen.version) continue;
      seen = { bytes, screen };
      render(screen);
    } catch (error) {
      if (session !== mine) return;
      if (error.refused === "gone") return ended(GONE, "gone");
      failures += 1;
      if (failures > 2) text($("note"), "연결이 끊겼어요. 다시 연결하고 있어요.");
      await new Promise((done) => setTimeout(done, Math.min(1000 * failures, 5000)));
      // What was shown may be over: ask for it again as it is now.
      seen = null;
    }
  }
}

const hand = hands({
  canvas: $("picture"),
  scroller: $("scroller"),
  field: $("typed"),
  act: (act) => {
    if (seen?.screen.kind !== "view") return;
    queue(waiting, act);
    // A hover or a turn of the wheel can wait for more of the same; a press or a key cannot.
    setTimeout(passOn, act.do === "move" || act.do === "wheel" ? 40 : 0);
  },
});

/** Sends what waits, one message after the other. One that is lost is not sent again. */
async function passOn() {
  if (sending) return;
  sending = true;
  while (waiting.length && session && seen?.screen.kind === "view") {
    const screen = seen;
    const plain = packActs((acted += 1), take(waiting));
    try {
      const message = await seal(session.publicKey, screen.bytes, plain);
      await call("act", {
        method: "POST",
        body: JSON.stringify({ version: screen.screen.version, ...message }),
      });
      if (seen === screen) text($("note"), null);
    } catch (error) {
      waiting = [];
      // Another place has it, or the screen changed: `follow` says what to show.
      if (error.refused !== "stale" && error.refused !== "gone") {
        text($("note"), "방금 한 조작을 전달하지 못했어요. 화면을 확인하고 다시 해 주세요.");
      }
    } finally {
      plain.fill(0);
    }
  }
  waiting = [];
  sending = false;
}

function leaveTab() {
  $("view").hidden = true;
  document.querySelector("main").classList.remove("wide");
  scene = null;
  waiting = [];
  hand.stop();
}

function button(label, act) {
  const made = document.createElement("button");
  made.type = "button";
  made.textContent = label;
  made.addEventListener("click", act);
  return made;
}

/** What the picture does not have: the other tabs, a dialog of the page, an open list. */
function tellTab(about) {
  const same = (name) => JSON.stringify(scene?.[name]) === JSON.stringify(about[name]);
  const act = (one) => { queue(waiting, one); passOn(); };
  text($("site"), about.site);
  // Another tab has no picture yet, and what is done on the one before goes nowhere.
  $("picture").setAttribute("aria-busy", String(!about.picture));
  if (!same("tabs")) {
    $("tabs").hidden = about.tabs.length < 2;
    $("tabs").replaceChildren(...about.tabs.map((tab) => {
      const made = button(tab.title || "새 탭", () => act({ do: "tab", tab: tab.id }));
      made.setAttribute("aria-current", String(tab.shown));
      return made;
    }));
  }
  if (!same("dialog")) {
    const dialog = about.dialog;
    $("dialog").hidden = !dialog;
    $("question").textContent = dialog?.kind === "beforeunload"
      ? "이 페이지를 떠날까요? 입력한 내용이 사라질 수 있어요." : dialog?.message ?? "";
    $("reply").hidden = dialog?.kind !== "prompt";
    $("reply").value = "";
    $("no").hidden = dialog?.kind === "alert";
    if (dialog) (dialog.kind === "prompt" ? $("reply") : $("yes")).focus();
  }
  if (!same("items")) {
    $("items").hidden = !about.items;
    $("items").replaceChildren(...(about.items ?? []).map((item, index) => {
      const made = button(item.text || "(빈 항목)", () => act({ do: "choose", item: index }));
      made.setAttribute("role", "option");
      made.setAttribute("aria-selected", String(item.selected));
      made.disabled = item.disabled;
      return made;
    }));
    $("items").querySelector("[aria-selected=true]")?.focus();
  }
}

/** Keeps the picture what the tab is, until something else is shown. */
async function showTab() {
  if (!$("view").hidden) return;
  viewed = true;
  $("view").hidden = false;
  document.querySelector("main").classList.add("wide");
  const mine = session;
  let failures = 0;
  while (session === mine && !$("view").hidden) {
    const query = new URLSearchParams();
    if (scene) {
      query.set("seen", scene.number);
      if (scene.picture) query.set("picture", scene.picture.number);
    }
    try {
      const response = await call(`scene?${query}`);
      const { about, jpeg } = readScene(await response.arrayBuffer());
      if (session !== mine || $("view").hidden) return;
      tellTab(about);
      if (jpeg) await hand.draw(about.picture, jpeg);
      // A picture that could not be drawn is asked for again.
      scene = about;
      failures = 0;
    } catch (error) {
      if (session !== mine || error.refused === "gone" || error.refused === "stale") return;
      failures += 1;
      await new Promise((done) => setTimeout(done, Math.min(500 * failures, 5000)));
    }
  }
}

async function send(kind, values, refuse) {
  const screen = seen;
  if (!session || screen?.screen.kind !== kind) return;
  const plain = pack(kind, values);
  if (!plain) return text($("note"), refuse);
  forget();
  render({ ...screen.screen, kind: "working" });
  try {
    const message = await seal(session.publicKey, screen.bytes, plain);
    await call("submit", {
      method: "POST",
      body: JSON.stringify({ version: screen.screen.version, ...message }),
    });
  } catch (error) {
    // Whether it arrived is not known without an answer: the state says what to do, and
    // nothing is sent again without the person.
    if (error.refused === "gone") return ended(GONE, "gone");
    seen = null;
    if (error.refused === "invalid") {
      render({ ...screen.screen, note: undefined });
      text($("note"), "입력한 값을 확인해 주세요.");
      seen = screen;
    }
  } finally {
    plain.fill(0);
  }
}

async function open(ticket, origin) {
  parentOrigin = origin;
  try {
    const response = await call("open", {
      method: "POST",
      body: JSON.stringify({ ticket, parent: origin }),
    });
    const opened = await response.json();
    session = { secret: opened.session, publicKey: fromBase64(opened.public_key) };
    tell("opened");
    await follow();
  } catch {
    ended(GONE, "gone");
  }
}

addEventListener("message", (event) => {
  if (event.source !== parent || event.source === window) return;
  const data = event.data;
  if (data?.type !== CHANNEL || typeof data.ticket !== "string" || session || parentOrigin) return;
  open(data.ticket, event.origin);
});

$("login").addEventListener("submit", (event) => {
  event.preventDefault();
  const [username, password] = [$("username").value, $("password").value];
  if (!username || !password) return text($("note"), "아이디와 비밀번호를 모두 입력해 주세요.");
  send("login", [username, password], "입력한 값이 너무 길어요.");
});

$("code").addEventListener("submit", (event) => {
  event.preventDefault();
  const digits = $("digits").value;
  const { min, max } = seen?.screen ?? {};
  if (digits.length < min || digits.length > max) {
    return text($("note"), min === max ? `숫자 ${min}자리를 입력해 주세요.` : `숫자 ${min}~${max}자리를 입력해 주세요.`);
  }
  send("code", [digits], "입력한 값이 너무 길어요.");
});

$("digits").addEventListener("input", () => {
  // A pasted or autofilled code can have spaces, a hyphen or full-width digits.
  // The length counts after that, so that what is pasted is not cut short before.
  const digits = $("digits").value.normalize("NFKC").replace(/\D/g, "").slice(0, seen?.screen.max);
  if (digits !== $("digits").value) $("digits").value = digits;
});

$("reveal").addEventListener("click", () => {
  const shown = $("password").type === "password";
  $("password").type = shown ? "text" : "password";
  $("reveal").textContent = shown ? "숨기기" : "보기";
  $("reveal").setAttribute("aria-pressed", String(shown));
  $("password").focus();
});

$("yes").addEventListener("click", () => {
  const prompt = scene?.dialog?.kind === "prompt";
  queue(waiting, { do: "answer", accept: true, ...(prompt && { text: $("reply").value }) });
  passOn();
});
$("no").addEventListener("click", () => {
  queue(waiting, { do: "answer", accept: false });
  passOn();
});
$("zoom").addEventListener("click", () => {
  const zoomed = $("view").classList.toggle("zoomed");
  $("zoom").textContent = zoomed ? "화면에 맞추기" : "크게 보기";
  $("zoom").setAttribute("aria-pressed", String(zoomed));
});
$("keyboard").addEventListener("click", () => $("typed").focus({ preventScroll: true }));
$("erase").addEventListener("click", () => {
  queue(waiting, { do: "key", key: "Backspace" });
  passOn();
});
$("done").addEventListener("click", async () => {
  $("done").disabled = true;
  // What was done last goes first, unless it does not get through.
  for (let wait = 0; sending && wait < 250; wait += 1) await new Promise((done) => setTimeout(done, 20));
  try {
    await call("done", { method: "POST", body: "{}" });
  } catch {
    if (session) text($("note"), "아직 돌려주지 못했어요. 잠시 뒤 다시 눌러 주세요.");
  }
  $("done").disabled = false;
});

$("stop").addEventListener("click", () => {
  $("stop").disabled = true;
  forget();
  call("close", { method: "POST", body: "{}" }).catch(() => {}).finally(() => {
    $("stop").disabled = false;
  });
});

addEventListener("input", () => { active = true; });
// A page kept for the back button keeps its fields too.
addEventListener("pagehide", () => {
  forget();
  $("username").value = "";
});

new ResizeObserver(() => tell("height", {
  height: Math.ceil(document.documentElement.getBoundingClientRect().height),
  // The tab is easier to read the more room the app gives it.
  wide: document.querySelector("main").classList.contains("wide"),
}))
  .observe(document.documentElement);
tell("ready");
