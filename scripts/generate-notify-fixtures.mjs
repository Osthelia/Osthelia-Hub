// Osthelia-Hub — scripts/generate-notify-fixtures
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

// Records how the current DiscordNotificationsWorker answers a set of requests, and which calls it
// makes to Discord. The Rust contract test replays the same cases.
//
// Usage: node scripts/generate-notify-fixtures.mjs <compiled worker directory>
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const workerDir = resolve(process.argv[2] ?? "../DiscordNotificationsWorker/dist");
const { handle } = await import(pathToFileURL(`${workerDir}/index.js`).href);

const env = { DISCORD_BOT_TOKEN: "token", SERVICE_KEYS: JSON.stringify({ "gc-stats": "key-gcs", osthelia: "key-osthelia" }) };
const id = "123456789012345678";
const url = "https://example.com/a.png";
const long = (n, c = "a") => c.repeat(n);
const times = (n, v) => Array.from({ length: n }, () => v);

const ok = [{ status: 200, body: { id: "111" } }, { status: 200, body: { id: "222" } }];
const limited = (retry_after) => ({ status: 429, body: { retry_after } });

const cases = [];
const add = (name, raw, { auth = "Bearer key-gcs", discord = ok, method = "POST", path = "/notify" } = {}) =>
  cases.push({ name, method, path, auth, raw, discord });
const body = (name, value, options) => add(name, JSON.stringify(value), options);
const message = (name, extra, options) => body(name, { discordId: id, service: "gc-stats", message: "hello", ...extra }, options);
const embed = (name, value, extra = {}) => body(`embed ${name}`, { discordId: id, service: "gc-stats", type: "embed", embed: value, ...extra });
const container = (name, value) => body(`container ${name}`, { discordId: id, service: "gc-stats", type: "container", container: value });
const block = (name, value) => container(`block ${name}`, { blocks: [value] });

// Routing, authentication, parsing.
message("no auth", {}, { auth: null });
message("wrong key", {}, { auth: "Bearer nope" });
message("not bearer", {}, { auth: "key-gcs" });
message("other service key", {}, { auth: "Bearer key-osthelia" });
add("unauthorized before parsing", "{", { auth: null });
add("GET notify", null, { method: "GET" });
add("PUT notify", "{}", { method: "PUT" });
add("unknown path", "{}", { path: "/nope" });
add("trailing slash", "{}", { path: "/notify/" });
for (const [name, raw] of [["empty", ""], ["broken", "{"], ["trailing comma", '{"a":1,}']]) add(`json ${name}`, raw);
add("json with BOM", `\ufeff${JSON.stringify({ discordId: id, service: "gc-stats", message: "bom" })}`);
for (const [name, raw] of [["null", "null"], ["number", "3"], ["string", '"x"'], ["array", "[]"], ["object", "{}"]]) add(`body ${name}`, raw);

// Top level.
for (const [name, value] of [["short", long(16, "1")], ["min", long(17, "1")], ["max", long(20, "1")], ["long", long(21, "1")], ["letters", "12345678901234567a"], ["number", 123456789012345678], ["arabic digits", long(18, "\u0661")], ["newline", `${id}\n`]])
  message(`discordId ${name}`, { discordId: value });
message("service other", { service: "osthelia" });
message("service missing", { service: undefined });
message("type null", { type: null });
message("type unknown", { type: "video" });
message("type number", { type: 1 });
message("type explicit", { type: "message" });

// Plain message.
message("ok", {});
message("missing text", { message: undefined });
message("blank", { message: " \n\t\u00a0\ufeff " });
message("next line char", { message: "\u0085" });
message("number text", { message: 4 });
message("1900", { message: long(1900) });
message("1901", { message: long(1901) });
message("950 astral", { message: long(950, "😀") });
message("951 astral", { message: long(951, "😀") });
message("unknown field ignored", { extra: true });
message("images", { images: [url, "HTTPS://EXAMPLE.COM/b.png"] });
message("images empty", { images: [] });
message("images null", { images: null });
message("images 5", { images: times(5, url) });
message("images http", { images: ["http://example.com/a.png"] });
message("images not url", { images: ["nope"] });
message("images not array", { images: url });
for (const [name, value] of [["no host", "https://"], ["spaces", "  https://example.com  "], ["one slash", "https:/example.com"], ["bad port", "https://example.com:99999"], ["ip", "https://127.0.0.1/x"], ["unicode", "https://exämple.com/é"], ["space in host", "https://exa mple.com"]])
  message(`url ${name}`, { images: [value] });
message("button", { button: { label: "Open", url } });
message("button null", { button: null });
message("button string", { button: "x" });
message("button array", { button: [] });
message("button no label", { button: { url } });
message("button label 80", { button: { label: long(80), url } });
message("button label 81", { button: { label: long(81), url } });
message("button bad url", { button: { label: "Open", url: "http://x.y" } });

// Embed.
const full = { title: "t", description: "d", url, color: 5763719, timestamp: "2026-09-25T12:00:00.000Z", authorName: "a", authorUrl: url, authorIconUrl: url, thumbnailUrl: url, imageUrl: url, footerText: "f", footerIconUrl: url, fields: [{ name: "n", value: "v", inline: true }, { name: "n", value: "v" }] };
embed("full", full, { button: { label: "Open", url } });
body("embed missing", { discordId: id, service: "gc-stats", type: "embed" });
for (const [name, value] of [["null", null], ["string", "x"], ["array", []], ["empty", {}], ["unknown only", { nope: 1 }]]) embed(name, value);
embed("empty fields", { fields: [] });
embed("author url without name", { authorUrl: url, authorIconUrl: url, footerIconUrl: url });
for (const [key, max] of [["title", 256], ["description", 4096], ["authorName", 256], ["footerText", 2048]]) {
  embed(`${key} max`, { [key]: long(max) });
  embed(`${key} over`, { [key]: long(max + 1) });
  embed(`${key} blank`, { [key]: " " });
  embed(`${key} null`, { [key]: null });
}
for (const key of ["url", "authorUrl", "authorIconUrl", "thumbnailUrl", "imageUrl", "footerIconUrl"]) embed(`${key} http`, { [key]: "http://x.y" });
for (const color of [0, 16777215, 16777216, -1, 1.5, "1", null]) embed(`color ${JSON.stringify(color)}`, { color });
add("embed color float integer", `{"discordId":"${id}","service":"gc-stats","type":"embed","embed":{"color":5.0}}`);
for (const timestamp of ["2026-09-25", "2026-09-25T12:00:00+02:00", "nope", 0, null]) embed(`timestamp ${JSON.stringify(timestamp)}`, { timestamp });
embed("first error wins", { title: "", color: -1 });
embed("bad button", full, { button: {} });
for (const [name, fields] of [["not array", {}], ["26", times(26, { name: "n", value: "v" })], ["25", times(25, { name: "n", value: "v" })], ["string item", ["x"]], ["array item", [[]]], ["no name", [{ value: "v" }]], ["name over", [{ name: long(257), value: "v" }]], ["no value", [{ name: "n" }]], ["value over", [{ name: "n", value: long(1025) }]], ["inline string", [{ name: "n", value: "v", inline: "yes" }]], ["inline null", [{ name: "n", value: "v", inline: null }]]])
  embed(`fields ${name}`, { fields });

// Container.
const text = { kind: "text", content: "hi" };
container("full", { accentColor: 1, spoiler: false, blocks: [text, { kind: "images", urls: [url] }, { kind: "separator" }, { kind: "separator", large: true, divider: false }, { kind: "buttons", buttons: [{ label: "Open", url }] }] });
body("container missing", { discordId: id, service: "gc-stats", type: "container" });
for (const [name, value] of [["null", null], ["string", "x"], ["array", []], ["empty", {}]]) container(name, value);
for (const accentColor of [-1, 16777216, "red", null]) container(`accent ${accentColor}`, { accentColor, blocks: [text] });
container("spoiler string", { spoiler: "no", blocks: [text] });
container("spoiler true", { spoiler: true, blocks: [text] });
container("no blocks", { blocks: [] });
container("20 blocks", { blocks: times(20, text) });
container("21 blocks", { blocks: times(21, text) });
for (const [name, value] of [["null", null], ["string", "x"], ["array", []], ["no kind", {}], ["bad kind", { kind: "video" }]]) block(name, value);
block("text 4000", { kind: "text", content: long(4000) });
block("text 4001", { kind: "text", content: long(4001) });
block("images none", { kind: "images", urls: [] });
block("images 10", { kind: "images", urls: times(10, url) });
block("images 11", { kind: "images", urls: times(11, url) });
block("images bad", { kind: "images", urls: ["x"] });
block("separator large string", { kind: "separator", large: "yes" });
block("separator divider null", { kind: "separator", divider: null });
block("buttons none", { kind: "buttons", buttons: [] });
block("buttons 6", { kind: "buttons", buttons: times(6, { label: "a", url }) });
block("buttons null item", { kind: "buttons", buttons: [null] });
block("buttons bad label", { kind: "buttons", buttons: [{ url }] });

// Discord answers.
const forbidden = (code) => ({ status: 403, body: { code } });
const [channel, sent] = ok;
for (const [name, discord] of [
  ["channel dm blocked", [forbidden(50007)]],
  ["channel forbidden", [forbidden(50001)]],
  ["channel 500", [{ status: 500, body: {} }]],
  ["message dm blocked", [channel, forbidden(50007)]],
  ["message 400", [channel, { status: 400, body: { code: 50035 } }]],
  ["message 50007 without 403", [channel, { status: 400, body: { code: 50007 } }]],
  ["one rate limit", [limited(0), channel, sent]],
  ["two rate limits on message", [channel, limited(0.01), limited(0), sent]],
  ["rate limited three times", [limited(0), limited(0), limited(0)]],
  ["rate limited too long", [limited(3.5)]],
  ["rate limited without delay", [{ status: 429, body: {} }, channel, sent]],
  ["rate limited header too long", [{ status: 429, body: {}, retryAfter: "10" }]],
  ["rate limited header unreadable", [{ status: 429, body: {}, retryAfter: "soon" }]],
]) message(`discord ${name}`, {}, { discord });

let script = [];
let calls = [];
globalThis.fetch = async (target, init) => {
  calls.push({ path: new URL(target).pathname.replace("/api/v10", ""), payload: JSON.parse(init.body) });
  const next = script.shift();
  if (!next) throw new Error(`unexpected Discord call: ${target}`);
  return new Response(JSON.stringify(next.body), { status: next.status, headers: next.retryAfter ? { "Retry-After": next.retryAfter } : {} });
};

const results = [];
for (const c of cases) {
  script = [...c.discord];
  calls = [];
  const request = new Request(`http://worker${c.path}`, {
    method: c.method,
    headers: c.auth ? { Authorization: c.auth } : {},
    body: c.method === "GET" ? undefined : c.raw,
  });
  const response = await handle(request, env);
  const used = c.discord.slice(0, c.discord.length - script.length);
  results.push({ ...c, discord: used, status: response.status, response: await response.json(), calls });
}

const target = new URL("../crates/features/notifications/tests/fixtures/contract.json", import.meta.url);
writeFileSync(target, `[\n${results.map((r) => JSON.stringify(r)).join(",\n")}\n]\n`);
console.log(`${results.length} cases written`);
