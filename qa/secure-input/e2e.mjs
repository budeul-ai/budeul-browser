// The whole way of a sign-in, with nothing replaced but the site: a person at a real Chrome, a
// chat app, the input area, the service in its container and its Chromium. Run by run.sh.

import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdir, mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";

import { startHost } from "./host.mjs";
import { sleep, startPerson, until } from "./person.mjs";

const run = promisify(execFile);
const { NB_CONTAINER: container, NB_SERVICE: service, NB_INPUT: input, NB_CHAT_PORT: port, NB_TOKENS: tokens, NB_PICTURES: pictures } = process.env;
const file = await readFile(tokens, "utf8");
const [agentToken, controlToken] = ["AGENT", "CONTROL"].map((scope) => (
  file.match(new RegExp(`^BUDEUL_BROWSER_${scope}_TOKEN=(.+)$`, "m"))[1]));

// What the fixture site takes (qa/fixtures/server/src/signin.rs), and one it does not.
const NAME = "moon.rabbit@example.com";
const WORD = "Gyesu-나무아래 7!";
const CODE = "482913";
const WRONG = "Gyesu-잘못된값 3?";
const ANSWER = "삼천이백";
const SITE = "http://127.0.0.1:18080";

const inside = async (...args) => (await run("podman", ["exec", ...args], { maxBuffer: 1 << 26 })).stdout;
const cli = (...args) => inside("--user", "1000:1000", container, "budeul-browser", "--run-dir", "/run/budeul-browser", ...args);
const inWorkspace = (workspace, ...args) => cli("--workspace", workspace, ...args);
const site = (path, method = "GET") => inside("--user", "65534:65534", container, "python3", "-c",
  `import urllib.request as r; print(r.urlopen(r.Request(${JSON.stringify(`${SITE}/signin/_/${path}`)}, method=${JSON.stringify(method)})).read().decode())`);
const submissions = async () => JSON.parse(await site("log"));

const host = await startHost({ port: Number(port), service, agent: agentToken, control: controlToken });
const person = await startPerson();
const state = async () => (await host.asApp("GET", "/v1/state")).body.control;
const listed = async () => (await host.asApp("GET", "/v1/input/requests")).body.requests;
const page = (variant) => `${SITE}/signin/${variant}/login`;
/** The chat page, new for each case. */
let chat;
/** What the page of the first case sent, and of the one with a check. */
let first = [];
let answered = [];

/** The agent asks for a person on `url`, who gets the tab itself. */
async function viewed(url, reason, tab = chat) {
  await site("reset", "POST");
  const agent = host.run(url, { reason });
  await tab.click("화면 열기");
  await showsTab(tab);
  return { agent };
}
const showsTab = async (tab) => {
  await says(tab, "사이트 화면에서 직접 확인해 주세요");
  await until("a picture", () => tab.colour(5, 5).then((seen) => seen?.some((part) => part > 0)));
};

/** The agent asks, and the person opens the card. `agent` is the agent's run, still going. */
async function opened(variant, tab = chat) {
  await site("reset", "POST");
  const agent = host.run(page(variant));
  await tab.click("로그인하기");
  await until("the login fields", async () => (await tab.area())?.includes("시험 사이트 로그인"));
  return { agent };
}
async function login(tab, name, word) {
  await tab.typeInto("username", name);
  await tab.typeInto("password", word);
  await tab.press("로그인");
}
const says = (tab, words) => until(`"${words}"`, async () => (await tab.area())?.includes(words));
async function picture(name, tab = chat) {
  if (pictures) await tab.picture(join(pictures, `${name}.png`));
}

/** Another conversation of the same profile, open. */
async function secondRoom() {
  await cli("workspace", "ensure", "--thread-id", "room-2", "--name", "둘째 대화");
  const rows = JSON.parse(await cli("--json", "workspace", "list"));
  const { workspace } = rows.find((row) => row.thread_id === "room-2");
  await cli("workspace", "open", workspace);
  return workspace;
}
/** A chat page that shows nothing but the card of this request. */
async function onlyCard(request) {
  const tab = await person.open(`${host.origin}/`);
  await until("the second card", () => tab.evaluate(`!!document.querySelector('[data-request="${request}"]')`));
  await tab.evaluate(`document.querySelectorAll('.card:not([data-request="${request}"])').forEach((card) => card.remove())`);
  return tab;
}
const RESTART = "a restart of the service is said, not hidden";
const cases = {
  async "a wrong password, a right one, and the agent goes on"() {
    const run = host.run(page("plain"));
    await until("the card", async () => (await chat.evaluate("document.body.innerText")).includes("로그인하기"));
    await picture("card");
    await chat.click("로그인하기");
    await until("the login fields", async () => (await chat.area())?.includes("시험 사이트 로그인"));
    assert.equal(await state(), "human");
    assert.equal((await host.tool("snapshot", {})).body.error.code, "human_in_control");
    await picture("login");
    await login(chat, NAME, WRONG);
    await says(chat, "다시 보여줬어요");
    assert.equal(await chat.within("document.getElementById('password').value"), "");
    await picture("again");
    await chat.typeInto("password", WORD);
    await chat.press("로그인");
    await says(chat, "입력이 끝났어요");
    await picture("ended");
    const { data } = await run;
    assert.deepEqual([data.outcome, data.site, data.by], ["handed_back", "left_login_page", "시험 사용자"]);
    assert.equal(await state(), "agent");
    assert.ok(host.lines.at(-1).text.includes("달토끼님, 반갑습니다"), "the agent reads the page behind the login");
    assert.deepEqual((await submissions()).map(({ right }) => right), [false, true]);
    first = chat.requests;
  },

  async "the page the person types in sends only to its own origin, sealed"() {
    const sent = first.filter(({ method }) => method === "POST");
    const toInput = sent.filter(({ url }) => url.startsWith(`${input}/`));
    assert.ok(toInput.filter(({ url }) => url.endsWith("/submit")).length === 2, "two submissions");
    for (const { url, postData = "" } of sent) {
      assert.ok(url.startsWith(`${input}/input/v1/`) || url.startsWith(`${host.origin}/`), url);
      for (const needle of [NAME, WORD, WRONG]) assert.ok(!postData.includes(needle), url);
    }
    // The chat page cannot look into the input area.
    assert.equal(await chat.evaluate(`(() => { const f = document.createElement("iframe"); f.src = "${input}/input/v1/";
      document.body.append(f); return new Promise((done) => { f.onload = () => {
        let seen; try { seen = f.contentDocument === null; } catch { seen = true; } f.remove(); done(seen); }; }); })()`), true);
  },

  async "a code after the password"() {
    const { agent } = await opened("otp");
    await login(chat, NAME, WORD);
    await says(chat, "시험 사이트 인증번호");
    await picture("code");
    await chat.typeInto("digits", "111111");
    await chat.press("확인");
    await says(chat, "다시 보여줬어요");
    await chat.typeInto("digits", "482 913");
    await chat.press("확인");
    const { data } = await agent;
    assert.equal(data.site, "left_login_page");
    assert.deepEqual((await submissions()).map(({ step, right }) => [step, right]), [["login", true], ["code", false], ["code", true]]);
  },

  async "an approval on the phone"() {
    const { agent } = await opened("approve");
    await login(chat, NAME, WORD);
    await says(chat, "휴대폰에서 승인해 주세요");
    await picture("approve");
    await site("approve", "POST");
    assert.equal((await agent).data.site, "left_login_page");
  },

  async "a login drawn by script, whose button comes alive with the last key"() {
    const { agent } = await opened("script");
    await login(chat, NAME, WORD);
    assert.equal((await agent).data.site, "left_login_page");
    assert.equal((await submissions()).length, 1);
  },

  async "a check for a person that they give back as it is"() {
    const { agent } = await opened("picture");
    await login(chat, NAME, WRONG);
    await showsTab(chat);
    assert.equal(await state(), "human");
    await chat.press("에이전트에게 돌려주기");
    await says(chat, "에이전트에게 돌려줬어요");
    assert.deepEqual([(await agent).data.site, await state()], ["person_check", "agent"]);
  },

  // Sites change their words and their checks. What no rule knows is shown as it is, and the
  // person goes on in the same place: a tab that opens, a list, a dialog.
  async "a check that no rule knows is passed in the tab itself"() {
    const { agent } = await opened("puzzle");
    await login(chat, NAME, WORD);
    await showsTab(chat);
    await picture("tab");
    await chat.clickPicture(160, 320);
    await until("the receipt", async () => (await chat.area())?.includes("영수증"));
    await until("its tab", () => chat.within(`document.querySelectorAll("#tabs button").length === 2
      && document.querySelector("#tabs [aria-current=true]").textContent === "영수증"`));
    await picture("tab-receipt");
    await sleep(300);
    await chat.clickPicture(160, 320);
    await until("one tab", () => chat.within(`document.getElementById("tabs").hidden`));
    await chat.clickPicture(160, 380);
    await chat.compose(`${ANSWER}일`);
    await chat.key("Backspace", 8);
    await chat.clickPicture(160, 440);
    await until("the list", () => chat.within(`document.querySelectorAll("#items button").length === 3`));
    await picture("tab-list");
    await chat.press("원");
    await until("no list", () => chat.within(`document.getElementById("items").hidden`));
    await chat.clickPicture(160, 500);
    await says(chat, "이 답을 보낼까요?");
    await picture("tab-dialog");
    await chat.press("확인");
    await until("the answer", async () => (await submissions()).length === 2);
    assert.deepEqual((await submissions()).map(({ step, right }) => [step, right]), [["login", true], ["answer", true]]);
    assert.equal(await state(), "human", "the person has it until they give it back");
    await chat.press("에이전트에게 돌려주기");
    const { data } = await agent;
    assert.deepEqual([data.outcome, data.site, data.by], ["handed_back", "left_login_page", "시험 사용자"]);
    assert.ok(host.lines.at(-1).text.includes("달토끼님, 반갑습니다"), "the agent goes on");
    answered = chat.requests;
  },

  async "what is done in the tab leaves this page sealed"() {
    const acts = answered.filter(({ method, url }) => method === "POST" && url.endsWith("/act"));
    assert.ok(acts.length >= 8, `${acts.length} messages`);
    for (const { postData = "" } of acts) {
      assert.deepEqual(Object.keys(JSON.parse(postData)).sort(), ["ct", "enc", "version"]);
      assert.ok(!postData.includes(ANSWER) && !postData.includes("press"));
    }
  },

  async "a CAPTCHA the agent met, and a person who changes their mind"() {
    const { agent } = await viewed(`${SITE}/signin/red/colour`, "captcha");
    assert.deepEqual((await chat.colour(600, 400)).map((part) => part > 128), [true, false, false]);
    // The agent has no way in meanwhile.
    assert.equal((await host.tool("act", { steps: [{ do: "goto", url: page("plain") }] })).body.error.code, "human_in_control");
    await chat.press("그만두기");
    assert.equal((await agent).data.outcome, "declined");
    const { agent: again } = await viewed(`${SITE}/signin/red/colour`, "captcha");
    await chat.clickPicture(600, 400);
    await until("another colour", async () => (await chat.colour(600, 400))[1] > 128);
    await chat.press("에이전트에게 돌려주기");
    const { data } = await again;
    assert.deepEqual([data.outcome, data.site], ["handed_back", undefined]);
  },

  async "a finger on a phone taps, scrolls and drags"() {
    const phone = await person.open(`${host.origin}/`, { width: 390, height: 780, phone: true });
    const { agent } = await viewed(`${SITE}/signin/red/colour`, "captcha", phone);
    const is = (colour) => async () => {
      const [red, green, blue] = await phone.colour(600, 400);
      return [red > 200, green > 200, blue > 200].join() === colour.join();
    };
    const [RED, GREEN, BLUE, WHITE] = [[true, false, false], [false, true, false], [false, false, true], [true, true, true]];
    const pull = [[600, 600], [600, 450], [600, 300], [600, 150]];
    for (let pulls = 0; pulls < 8 && !(await is(WHITE)()); pulls += 1) {
      await phone.finger(pull);
      await sleep(300);
    }
    assert.ok(await is(WHITE)(), "a finger that moves scrolls");
    for (let pulls = 0; pulls < 8 && !(await is(RED)()); pulls += 1) {
      await phone.finger(pull.toReversed());
      await sleep(300);
    }
    assert.ok(await is(RED)(), "and presses nothing");
    await phone.finger([[600, 400]]);
    await until("the tap", is(GREEN));
    await phone.finger([[300, 400], [500, 400], [700, 400], [900, 400]], { rest: 500 });
    await until("the drag of a finger that rested first", is(BLUE));
    await picture("phone", phone);
    await phone.press("크게 보기");
    assert.ok(await phone.within(`(() => { const s = document.getElementById("scroller"); return s.scrollWidth > s.clientWidth * 2; })()`));
    await picture("phone-large", phone);
    // At its end the larger picture stays, and the tab scrolls.
    for (let pulls = 0; pulls < 12 && !(await is(WHITE)()); pulls += 1) {
      const top = await phone.within(`document.getElementById("scroller").scrollTop`);
      await phone.finger([320, 240, 160, 80].map((y) => [200, top + y]));
      await sleep(300);
    }
    assert.ok(await is(WHITE)(), "the tab scrolls under the larger picture");
    await phone.press("에이전트에게 돌려주기");
    assert.equal((await agent).data.outcome, "handed_back");
    await phone.close();
  },

  async "two conversations show their tabs at once, each its own"() {
    const second = await secondRoom();
    const { agent } = await viewed(`${SITE}/signin/red/colour`, "captcha");
    await inWorkspace(second, "act", "goto", `${SITE}/signin/blue/colour`);
    await inWorkspace(second, "request-help", "captcha", "둘째 대화의 확인");
    const ticket = (await until("two requests", async () => { const all = await listed(); return all.length === 2 && all; }))
      .find((request) => request.workspace === second).request_id;
    const other = await onlyCard(ticket);
    await other.click("화면 열기");
    await showsTab(other);
    const colours = async () => [await chat.colour(600, 400), await other.colour(600, 400)]
      .map((colour) => ["red", "lime", "blue"][colour.indexOf(Math.max(...colour))]);
    for (let look = 0; look < 20; look += 1) {
      assert.deepEqual(await colours(), ["red", "blue"]);
      await sleep(50);
    }
    await other.clickPicture(600, 400);
    await until("the second to change", async () => (await colours())[1] === "lime");
    assert.deepEqual(await colours(), ["red", "lime"], "the click went to one tab");
    await chat.clickPicture(600, 400);
    await until("the first to change", async () => (await colours())[0] === "lime");
    await other.press("에이전트에게 돌려주기");
    assert.match(await inWorkspace(second, "request-help", "--status", ticket), /handed/);
    assert.equal(await state(), "human", "the first goes on");
    // The page moves when the second card goes: the next click waits for that.
    await until("the second card to go", () => chat.evaluate(`document.querySelectorAll(".card").length === 1`));
    await chat.press("에이전트에게 돌려주기");
    const { data } = await agent;
    assert.deepEqual([data.outcome, data.by, data.site], ["handed_back", "시험 사용자", undefined]);
    await other.close();
    await cli("workspace", "close", second);
  },

  async "three wrong passwords and no fourth"() {
    const { agent } = await opened("plain");
    for (const left of [2, 1]) {
      await login(chat, NAME, WRONG);
      await says(chat, left === 1 ? "마지막 기회예요" : "다시 보여줬어요");
    }
    await login(chat, NAME, WRONG);
    await says(chat, "로그인하지 못했어요");
    assert.equal((await agent).data.site, "still_on_login_page");
    assert.equal((await submissions()).length, 3);
    // Nothing that was typed is left in the tab that the agent gets back.
    const seen = (await host.tool("snapshot", {})).body.text;
    assert.ok(!seen.includes(NAME) && !seen.includes("value"), seen);
  },

  async "the person stops, and says no"() {
    const { agent } = await opened("plain");
    await chat.typeInto("username", NAME);
    await chat.press("그만두기");
    assert.equal((await agent).data.outcome, "declined");
    const again = host.run(page("plain"));
    await chat.click("나중에");
    assert.equal((await again).data.outcome, "declined");
    assert.deepEqual([await submissions(), await state()], [[], "agent"]);
  },

  async "another tab takes the place of the first, with a ticket of its own"() {
    const { agent } = await opened("plain");
    await chat.typeInto("username", NAME);
    const other = await person.open(`${host.origin}/`, { width: 390, height: 780 });
    await other.click("로그인하기");
    await says(chat, "이 입력은 닫혔어요");
    await says(other, "시험 사이트 로그인");
    assert.equal(await chat.within("document.getElementById('username').value"), "");
    await picture("narrow", other);
    await other.dark();
    await picture("narrow-dark", other);
    await login(other, NAME, WORD);
    assert.equal((await agent).data.site, "left_login_page");
    await other.close();
  },

  // No rule has this page, so the person signs in on it themselves. It is drawn by script and
  // keeps what was typed: the agent must not read the password there.
  async "a login that is not registered, in the tab itself"() {
    const { agent } = await viewed(page("placed"), "sign_in");
    await chat.clickPicture(160, 320);
    await chat.type("somebody");
    await chat.key("Tab", 9);
    await chat.type(WRONG);
    await chat.clickPicture(160, 440);
    await until("the login to be refused", async () => (await submissions()).length === 1);
    await picture("tab-login");
    await chat.press("에이전트에게 돌려주기");
    const { data } = await agent;
    assert.deepEqual([data.outcome, data.site], ["handed_back", undefined]);
    assert.equal(await state(), "agent");
  },

  async "a registered login that does not look as it did"() {
    const { agent } = await viewed(page("get"), "sign_in");
    await chat.press("그만두기");
    assert.equal((await agent).data.outcome, "declined");
  },

  async "only the registered app, the app's token and the same person"() {
    const asked = await host.tool("act", { steps: [{ do: "goto", url: page("plain") }] });
    assert.ok(!asked.body.error);
    const { data } = (await host.tool("request_help", { reason: "sign_in", message: "로그인" })).body;
    const path = `/v1/input/requests/${data.request_id}`;
    const as = async (token, body, to = service + path + "/ticket") => {
      const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" };
      return (await fetch(to, { method: "POST", headers, body: JSON.stringify(body) })).status;
    };
    const mine = { user: "u1", parent_origin: host.origin };
    assert.equal(await as(agentToken, mine), 403);
    assert.equal(await as("0".repeat(64), mine), 401);
    assert.equal(await as(controlToken, { ...mine, parent_origin: "https://evil.example" }), 403);
    assert.equal(await as(controlToken, mine), 200);
    assert.equal(await as(controlToken, { ...mine, user: "u2" }), 403);
    // The input listener has the page and nothing of the service.
    for (const elsewhere of ["/v1/state", "/v1/input/requests", "/mcp", "/readyz", "/"]) {
      assert.equal((await fetch(input + elsewhere)).status, 404, elsewhere);
    }
    // An app on an origin that is not registered cannot hold the page.
    const other = await person.open(`http://127.0.0.1:${port}/`);
    await other.evaluate(`document.body.append(Object.assign(document.createElement("iframe"), { src: "${input}/input/v1/" }))`);
    await until("the frame to be refused", async () => !(await other.within("document.getElementById('title')?.textContent")));
    assert.equal(await other.evaluate(`new Promise((done) => {
      addEventListener("message", () => done("spoke")); setTimeout(() => done("silent"), 1500); })`), "silent");
    await other.close();
    assert.equal((await host.asApp("POST", `${path}/cancel`, {})).status, 204);
    await until("the agent to have it back", async () => (await state()) === "agent");
  },

  async "two conversations sign in at once, and neither waits for the other"() {
    const second = await secondRoom();
    const { agent } = await opened("slow");
    await inWorkspace(second, "act", "goto", page("otp-auto"));
    await inWorkspace(second, "request-help", "sign_in", "둘째 대화의 로그인");
    const both = await until("two requests", async () => { const all = await listed(); return all.length === 2 && all; });
    assert.deepEqual(both.map(({ workspace, thread_id }) => [workspace, thread_id ?? null]).sort(), [["default", null], [second, "room-2"]].sort());
    await login(chat, NAME, WORD);
    // The first waits ten seconds for its site. The second goes all the way meanwhile.
    const ticket = both.find((request) => request.workspace === second).request_id;
    const other = await onlyCard(ticket);
    await other.click("로그인하기");
    await says(other, "시험 사이트 로그인");
    await login(other, NAME, WORD);
    await says(other, "시험 사이트 인증번호");
    await other.typeInto("digits", CODE);
    await other.press("확인");
    await says(other, "입력이 끝났어요");
    assert.match(await inWorkspace(second, "snapshot"), /달토끼님, 반갑습니다/);
    assert.match(await inWorkspace(second, "request-help", "--status", ticket), /went on from its login page/);
    assert.equal((await agent).data.site, "left_login_page");
    await other.close();
    await cli("workspace", "close", second);
  },

  async "a page that never rests is sent in a bounded number of pictures, and to nobody who is away"() {
    const { agent } = await viewed(`${SITE}/signin/plain/moving`, "captcha");
    const each = async (seconds) => {
      const asked = () => chat.requests.filter(({ url }) => url.includes("/scene?")).length;
      const before = asked();
      await sleep(seconds * 1000);
      return (asked() - before) / seconds;
    };
    const often = await each(3);
    assert.ok(often > 5 && often <= 26, `${often} pictures a second`);
    await chat.minimize(true);
    await until("the window to be away", () => chat.within("document.hidden"));
    await sleep(500);
    assert.equal(await each(2), 0);
    await chat.minimize(false);
    await until("the window to be back", () => chat.within("!document.hidden"));
    assert.ok(await each(2) > 5, "it goes on");
    // A window that was away loses the clicks in its frames, so the app ends it.
    const [{ request_id }] = await listed();
    await host.asApp("POST", `/v1/input/requests/${request_id}/cancel`, {});
    assert.equal((await agent).data.outcome, "declined");
  },

  async "the agent asks over MCP"() {
    let id = 0;
    const mcp = async (method, params) => {
      const response = await fetch(`${service}/mcp`, {
        method: "POST",
        headers: { Authorization: `Bearer ${agentToken}`, "Content-Type": "application/json", Accept: "application/json, text/event-stream",
          ...(method === "initialize" ? {} : { "Mcp-Protocol-Version": "2025-11-25" }) },
        body: JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }),
      });
      const text = await response.text();
      host.heard.push(text);
      return JSON.parse(text).result;
    };
    await mcp("initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "secure-input", version: "1" } });
    const tool = async (name, args) => (await mcp("tools/call", { name, arguments: args })).content[0].text;
    await tool("act", { steps: [{ do: "goto", url: page("plain") }] });
    const asked = await tool("request_help", { reason: "sign_in", message: "로그인" });
    const [request_id] = asked.match(/help-\w+-\w+/);
    const answer = tool("request_help", { request_id });
    await chat.click("로그인하기");
    await answer;
    const last = tool("request_help", { request_id });
    await login(chat, NAME, WORD);
    assert.match(await last, /went on from its login page/);
  },

  async [RESTART]() {
    const { agent } = await opened("plain");
    const [{ request_id }] = await listed();
    await run("podman", ["restart", "--time", "20", container]);
    await agent;
    await until("the service", () => fetch(`${service}/readyz`).then((r) => r.ok, () => false), 60);
    const { body } = await host.tool("request_help", { request_id });
    assert.equal(body.error.code, "browser_restarted");
    assert.deepEqual([await listed(), await state()], [[], "agent"]);
  },
};

/** The ways a value could be written down. */
function forms(value) {
  const bytes = Buffer.from(value);
  const all = [bytes, Buffer.from(value, "utf16le"), Buffer.from(encodeURIComponent(value)),
    Buffer.from(new URLSearchParams({ v: value }).toString().slice(2)), Buffer.from(bytes.toString("hex")),
    Buffer.from(JSON.stringify(value).slice(1, -1).replace(/[^\x20-\x7e]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`))];
  for (const shift of [0, 1, 2]) {
    const text = Buffer.concat([Buffer.alloc(shift), bytes]).toString("base64").replace(/=+$/, "").slice(shift && shift + 1, -1);
    all.push(Buffer.from(text), Buffer.from(text.replaceAll("+", "-").replaceAll("/", "_")));
  }
  return all;
}
const holds = (bytes, value) => forms(value).some((form) => bytes.includes(form));

async function* files(root) {
  for (const entry of await readdir(root, { withFileTypes: true, recursive: true })) {
    if (entry.isFile()) yield join(entry.parentPath, entry.name);
  }
}

/** Looks for what was typed in all that the service wrote or said. */
async function exposure() {
  const work = await mkdtemp(join(tmpdir(), "nb-exposure-"));
  const found = [];
  let looked = 0;
  try {
    const log = await run("podman", ["logs", container], { maxBuffer: 1 << 28 });
    const said = { "the log": Buffer.from(log.stdout + log.stderr), "what agent and app heard": Buffer.from(host.heard.join("\n")) };
    // The scan sees what is there: things that must be in each place.
    assert.ok(holds(said["the log"], "a request ended"), "the log was read");
    assert.ok(holds(said["what agent and app heard"], "input_changed"), "the answers were read");
    const chromium = `${work}/data`;
    await mkdir(chromium);
    await run("podman", ["cp", `${container}:/data/.`, chromium]);
    let journals = 0;
    for await (const path of files(chromium)) {
      const bytes = await readFile(path);
      looked += 1;
      if (path.endsWith(".jsonl") && bytes.includes(`${SITE}/signin/`)) journals += 1;
      said[path.slice(work.length)] = bytes;
    }
    assert.ok(journals > 0, "the journal was read");
    for (const [where, bytes] of Object.entries(said)) {
      for (const [what, value] of Object.entries({ NAME, WORD, WRONG })) {
        if (holds(bytes, value)) found.push(`${what} in ${where}`);
      }
      // What was typed into the site itself is in no writing of the service. The browser keeps
      // the text of a field that is no password, as it does for anybody.
      if (!where.startsWith("/data/profile") && holds(bytes, ANSWER)) found.push(`ANSWER in ${where}`);
      // Six digits turn up by chance in the browser's own files; in text they stand alone, and
      // as the browser keeps the text of a field they are twelve bytes.
      const alone = !where.startsWith("/data/profile") && /(?<![0-9a-zA-Z.])482 ?913(?![0-9a-zA-Z])/.test(bytes.toString("latin1"));
      if (alone || bytes.includes(Buffer.from(CODE, "utf16le"))) found.push(`CODE in ${where}`);
    }
  } finally {
    await rm(work, { recursive: true, force: true });
  }
  assert.deepEqual(found, []);
  return looked;
}

/** A restart leaves the browser with a new session file, so this looks before and after one. */
async function nothingLeft(when) {
  try {
    console.log(`PASS no value in the log, the answers or ${await exposure()} files of the volume ${when}`);
  } catch (error) {
    failed += 1;
    console.log(`FAIL what was typed is somewhere ${when}\n${error.stack}`);
  }
}

const only = process.argv.slice(2);
let failed = 0;
for (const [name, test] of Object.entries(cases)) {
  if (only.length && !only.some((part) => name.includes(part))) continue;
  if (test === cases[RESTART]) await nothingLeft("before the restart");
  const began = Date.now();
  await chat?.close();
  chat = await person.open(`${host.origin}/`);
  try {
    await test();
    console.log(`PASS ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
  } catch (error) {
    failed += 1;
    console.log(`FAIL ${name}\n${error.stack}\nthe chat: ${JSON.stringify(host.lines.slice(-4))}`);
    await picture(`failed-${failed}`).catch(() => {});
    for (const { request_id } of (await listed().catch(() => [])) ?? []) await host.asApp("POST", `/v1/input/requests/${request_id}/cancel`, {});
    await until("the agent to have the browser", async () => (await state()) === "agent").catch(() => {});
  }
}
await nothingLeft("at the end");
host.close();
await person.close();
process.exit(failed ? 1 : 0);
