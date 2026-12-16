// A small chat app around budeul-browser: what a host such as Agent N has to do so that a person
// signs in, or does what only a person can, from the conversation.
//
// The control token stays in this process. The page in the browser gets a request's name and
// site, and for the person who opens it a ticket; the password goes from the input area's
// iframe to the browser service and never passes through here. `heard` keeps every byte that
// came from the service on the agent's and the app's paths, so that a test can look for it.
//
// A real host knows who is signed in to it and shows a request only to that person. This one
// listens on loopback and has a single person.

import { randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";

const PAGE = new URL("chat.html", import.meta.url);

/**
 * @param {{port: number, service: string, agent: string, control: string, person?: string,
 *   url?: string, said?: (line: {who: string, text: string}) => void}} options
 *   `url` is the login page that the chat page offers first.
 */
export async function startHost({ port, service, agent, control, person = "시험 사용자", url: offered, said }) {
  const origin = `http://localhost:${port}`;
  const heard = [];
  const lines = [];
  const pages = new Set();
  const stop = new AbortController();
  let requests = [];
  let busy = false;

  async function call(token, method, path, body) {
    const response = await fetch(service + path, {
      method,
      signal: stop.signal,
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    heard.push(text);
    return { status: response.status, body: text ? JSON.parse(text) : null };
  }
  const asApp = (method, path, body) => call(control, method, path, body);

  /** One tool call of the agent: `{status, body: {text, data?, error?}}`. */
  const tool = (name, args) => call(agent, "POST", `/v1/tools/${name}`,
    { call_id: `chat-${randomUUID()}`, caller: "secure-input", arguments: args });

  function tell(page) {
    page.write(`data: ${JSON.stringify({ lines, requests, busy, url: offered })}\n\n`);
  }
  const tellAll = () => pages.forEach(tell);
  function say(who, text) {
    lines.push({ who, text });
    said?.({ who, text });
    tellAll();
  }

  async function refresh() {
    const { status, body } = await asApp("GET", "/v1/input/requests");
    if (status !== 200) return;
    requests = body.requests.map(({ request_id, name, site, message, view, stage }) => (
      { request_id, name, site, message, view, stage }));
    tellAll();
  }

  // The service says when a request changed; the list says how it stands.
  async function follow() {
    while (!stop.signal.aborted) {
      try {
        const headers = { Authorization: `Bearer ${control}` };
        const events = await fetch(`${service}/v1/events`, { headers, signal: stop.signal });
        await refresh();
        const decoder = new TextDecoder();
        for await (const chunk of events.body) {
          const text = decoder.decode(chunk, { stream: true });
          heard.push(text);
          if (/input_changed|lagged/.test(text)) await refresh();
        }
      } catch {
        // The service restarted, or this app stops.
      }
      await new Promise((done) => setTimeout(done, 500));
    }
  }

  /**
   * The agent's side: open the page, ask for a person, wait, look again. Says in the chat what
   * it does and returns how it ended. `detail` shows what the agent reads afterwards.
   */
  async function run(url, { reason = "sign_in", detail = true } = {}) {
    busy = true;
    tellAll();
    try {
      if (url) {
        say("agent", reason === "sign_in" ? "로그인이 필요한 일이에요. 로그인 화면을 열게요." : "화면을 열어 볼게요.");
        const went = await tool("act", { steps: [{ do: "goto", url }] });
        if (went.body.error) {
          say("agent", `화면을 열지 못했어요: ${went.body.error.code}`);
          return went.body;
        }
      }
      let answer = await tool("request_help", { reason, message: ASK[reason] });
      if (answer.body.data?.outcome === "pending") say("agent", "아래에서 직접 해 주세요. 끝나면 제가 이어서 할게요.");
      while (answer.body.data?.outcome === "pending") {
        answer = await tool("request_help", { request_id: answer.body.data.request_id });
      }
      const data = answer.body.data;
      say("agent", data ? AFTER[data.site ?? data.outcome] : `요청이 끊겼어요: ${answer.body.error?.code}`);
      if (data?.outcome === "handed_back") {
        const seen = await tool("snapshot", {});
        if (detail) say("sees", seen.body.text);
      }
      return answer.body;
    } catch (error) {
      if (!stop.signal.aborted) say("agent", "브라우저와 연결이 끊겼어요.");
      return { error: { code: "unreachable", message: String(error) } };
    } finally {
      busy = false;
      tellAll();
    }
  }

  const server = createServer(async (request, response) => {
    const answer = (status, body, type = "application/json") => {
      response.writeHead(status, { "Content-Type": type, "Cache-Control": "no-store" });
      response.end(typeof body === "string" ? body : JSON.stringify(body));
    };
    try {
      if (request.method === "GET" && request.url === "/") {
        return answer(200, await readFile(PAGE, "utf8"), "text/html; charset=utf-8");
      }
      if (request.method === "GET" && request.url === "/stream") {
        response.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store" });
        pages.add(response);
        request.on("close", () => pages.delete(response));
        return tell(response);
      }
      // Only this app's own page may act for the person.
      if (request.method !== "POST" || request.headers.origin !== origin) return answer(404, {});
      let text = "";
      for await (const chunk of request) text += chunk;
      const { request_id, url } = JSON.parse(text);
      if (request.url === "/ticket") {
        const ticket = await asApp("POST", `/v1/input/requests/${encodeURIComponent(request_id)}/ticket`,
          { user: person, parent_origin: origin });
        return answer(ticket.status, ticket.body);
      }
      if (request.url === "/cancel") {
        const ended = await asApp("POST", `/v1/input/requests/${encodeURIComponent(request_id)}/cancel`, {});
        return answer(ended.status === 204 ? 200 : ended.status, ended.body ?? {});
      }
      if (request.url === "/ask" && !busy) {
        run(url);
        return answer(202, {});
      }
      return answer(409, {});
    } catch {
      if (!response.headersSent) answer(500, {});
    }
  });
  await new Promise((done, failed) => server.once("error", failed).listen(port, "127.0.0.1", done));
  follow();

  const host = {
    origin, heard, lines, run, tool, asApp, say,
    close() {
      stop.abort();
      pages.forEach((page) => page.end());
      server.close();
      server.closeAllConnections();
    },
  };
  return host;
}

const ASK = {
  sign_in: "이어서 일하려면 로그인이 필요해요.",
  captcha: "사이트가 사람인지 물어요. 화면을 보고 직접 답해 주세요.",
};
const AFTER = {
  left_login_page: "로그인 화면을 벗어난 걸 확인했어요. 이어서 할게요.",
  still_on_login_page: "사이트가 아직 로그인 화면을 보여줘요. 아이디와 비밀번호를 확인한 뒤 다시 알려주세요.",
  person_check: "사이트가 아직 사람 확인을 기다려요. 준비되면 다시 알려주세요.",
  handed_back: "돌려받았어요. 화면을 읽어볼게요.",
  declined: "알겠어요. 그 일 없이 할 수 있는 일을 찾아볼게요.",
  nobody_came: "시간이 지나 요청을 닫았어요. 준비되면 다시 알려주세요.",
  left_idle: "입력이 없어 창을 닫았어요. 준비되면 다시 알려주세요.",
  unknown: "로그인됐는지 확인하지 못했어요. 사이트가 보여준 화면을 읽어볼게요.",
};
