// A chat page at which a person signs in to a real site themselves. Run by run.sh --try.
//
// The terminal says only how each try ended. What the agent reads behind the login is shown in
// the chat page and nowhere else, and nothing that is typed passes through this process.

import { readFile } from "node:fs/promises";

import { startHost } from "./host.mjs";

const { NB_SERVICE: service, NB_CHAT_PORT: port, NB_TOKENS: tokens, NB_URL: url } = process.env;
const file = await readFile(tokens, "utf8");
const [agent, control] = ["AGENT", "CONTROL"].map((scope) => file.match(new RegExp(`^BUDEUL_BROWSER_${scope}_TOKEN=(.+)$`, "m"))[1]);
const host = await startHost({ port: Number(port), service, agent, control });
host.url = url;
console.log(`${host.origin}/ 을 열고 카드에서 "로그인하기"를 눌러 주세요. 끝내려면 Ctrl-C를 누르세요.`);
await host.run(url);
host.lines.filter(({ who }) => who === "agent").forEach(({ text }) => console.log(text));
