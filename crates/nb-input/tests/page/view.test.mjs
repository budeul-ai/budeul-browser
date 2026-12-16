// What the page makes of a scene and of the person's hands, against src/http.rs and src/seal.rs.

import assert from "node:assert/strict";
import { test } from "node:test";
import { packActs, place, queue, readScene, take, textActs } from "../../page/view.js";

const utf8 = new TextEncoder();

test("reads what is told of the tab, and the picture after it", () => {
  const about = utf8.encode(JSON.stringify({ number: 3, site: "https://가.example" }));
  const body = (...rest) => {
    const all = new Uint8Array([0, 0, 0, about.length, ...about, ...rest]);
    return all.buffer;
  };
  assert.deepEqual(readScene(body(0xff, 0xd8)), {
    about: { number: 3, site: "https://가.example" },
    jpeg: new Uint8Array([0xff, 0xd8]),
  });
  assert.equal(readScene(body()).jpeg, null);
});

test("a message is JSON and zeros, and its length tells little", () => {
  const plain = packActs(4, [{ do: "text", text: "비" }]);
  assert.equal(plain.length, 256);
  assert.deepEqual(JSON.parse(new TextDecoder().decode(plain).replace(/\0+$/, "")), { seq: 4, acts: [{ do: "text", text: "비" }] });
  assert.equal(packActs(4, [{ do: "text", text: "비밀번호 열두 글자예요" }]).length, 256);
});

test("text is cut between characters, and a line break is a key", () => {
  assert.deepEqual(textActs("가\r\n나"), [{ do: "text", text: "가" }, { do: "key", key: "Enter" }, { do: "text", text: "나" }]);
  const acts = textActs("🐚".repeat(501));
  assert.deepEqual(acts.map(({ text }) => [...text].length), [500, 1]);
  assert.deepEqual(textActs(""), []);
});

test("a point of the window is a point of the tab, or its nearest edge", () => {
  const box = { left: 100, top: 50, width: 640, height: 356.5 };
  const tab = { width: 1280, height: 713 };
  assert.deepEqual(place({ clientX: 420, clientY: 100 }, box, tab), { x: 640, y: 100 });
  assert.deepEqual(place({ clientX: 0, clientY: 9999 }, box, tab), { x: 0, y: 713 });
});

test("the last move counts, turns add up, and the order stays", () => {
  const waiting = [];
  const move = (x) => ({ do: "move", x, y: 0 });
  const turn = (dy) => ({ do: "wheel", x: 0, y: 0, dx: 0, dy });
  const press = { do: "press", x: 2, y: 0, clicks: 1 };
  for (const act of [move(1), move(2), press, move(3), turn(5), turn(7)]) queue(waiting, act);
  assert.deepEqual(waiting, [move(2), press, move(3), turn(12)]);
});

test("a message holds what the daemon takes, and at least one act", () => {
  const waiting = textActs("뷁".repeat(3000));
  const sizes = [];
  while (waiting.length) sizes.push(packActs(1, take(waiting)).length);
  assert.equal(sizes.length, 3);
  // Sealed and in base64, a message stays below the 8 KB of a body.
  assert.ok(sizes.every((size) => (size * 4) / 3 + 300 < 8192), String(sizes));
  const many = Array.from({ length: 40 }, () => ({ do: "key", key: "Tab", shift: false }));
  assert.deepEqual([take(many).length, many.length], [32, 8]);
});
