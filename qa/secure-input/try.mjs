// A chat page at which a person signs in to a real site themselves. Run by run.sh --try.
//
// The terminal says only what the agent says in the chat. What it reads behind a login is
// shown in the chat page and nowhere else, and nothing that is typed passes through here.

import { readFile } from "node:fs/promises";

import { startHost } from "./host.mjs";

const { NB_SERVICE: service, NB_CHAT_PORT: port, NB_TOKENS: tokens, NB_URL: url } = process.env;
const file = await readFile(tokens, "utf8");
const [agent, control] = ["AGENT", "CONTROL"].map((scope) => (
  file.match(new RegExp(`^BUDEUL_BROWSER_${scope}_TOKEN=(.+)$`, "m"))[1]));
const host = await startHost({
  port: Number(port), service, agent, control, url,
  said: ({ who, text }) => { if (who === "agent") console.log(text); },
});
console.log(`브라우저에서 ${host.origin}/ 을 열고 카드의 "로그인하기"를 눌러 주세요. 사이트가 사람 확인을 요구하면 같은 자리에서 직접 답하고 "에이전트에게 돌려주기"를 누르세요. 끝내려면 여기서 Ctrl-C를 누르세요.`);
host.run(url);
