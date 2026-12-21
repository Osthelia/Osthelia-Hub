// Osthelia-Hub — scripts/generate-rules-fixtures
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

// Records what the current roster watch rules decide for a set of tweets. The Rust parity test replays
// the same cases against crates/features/tweet-watch/rules/gc-stats.toml.
//
// GC Stats removed these rules in 2.1.0, take them from its history to record the cases again.
//
// Usage:
//   transpile ../GC-Stats-Website/apps/web/src/lib/roster-watch/rules.ts to <dir>/rules.mjs, with rules.json inlined
//   node scripts/generate-rules-fixtures.mjs <dir>/rules.mjs
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const { applyRules, DEFAULT_RULES } = await import(pathToFileURL(resolve(process.argv[2])).href);

const cases = new Map();
const add = (text, media = []) => {
  const decision = applyRules({ text, mediaTypes: media });
  cases.set(JSON.stringify([text, media]), { text, media, rule: decision.excluded ? decision.ruleId : null });
};

const keywords = [
  ...DEFAULT_RULES.otherGames.anyKeywords,
  ...DEFAULT_RULES.otherGames.caseSensitiveKeywords,
  ...DEFAULT_RULES.neverExclude.anyKeywords,
  ...DEFAULT_RULES.exclude.flatMap((rule) => rule.anyKeywords ?? []),
];
const filler = "our team has some things planned for everyone this week";
for (const word of keywords) {
  for (const form of [word, word.toUpperCase(), word.toLowerCase()]) {
    add(`${filler} ${form}`);
    add(`${form}, ${filler}`, ["video"]);
    add(`${filler} x${form}`);
    add(`${filler} ${form}s`);
    add(`${filler} ${form}_1`);
    add(`${filler} é${form}é`);
    add(`#${form} ${filler}`);
    add(form);
  }
}

for (const score of ["2-1", "13 – 7", "2:0", "13 - 11", "100-2", "١-٢"]) {
  for (const word of ["final", "Win", "lost", "defeat", "beat", "vs", "Finale", "éwin", "winé", "nothing"]) {
    add(`${word} ${score} ${filler}`);
    add(`${filler} ${score} ${word}`);
    add(`${word}\n${score} ${filler}`);
    add(`${word} ${"x".repeat(45)} ${score}`);
  }
}

for (const text of [
  "", "   ", "gg", "GG well played everyone out there", "  gg wp to all of you today", "eggs for breakfast with the whole team",
  "ggwp to all of you out there", "https://t.co/x https://t.co/x", "🫵🫵🫵", "one two three", "one two three four",
  "🔥 @user #tag https://t.co/x one two", "@a @b @c @d @e", "1 2 3 4", "... !!! ??? ---",
  "VAMOOOOOOOOOS ahora mismo vamos", "yesssss go go", "yessssss go go", "YeSsSsSsS go go", "aaaaaa one two three four",
  "!!!!!!!! one two three four", "111111 one two three four", "ééééééé allez", "LET'S GOOOOOOO", "Welcome Nova",
  "Comunicado oficial 📰", "Nouvelle recrue 👀", "Big announcement today at 18:00 CET, stay tuned", "Something new on 12-15",
  "Welcome aboard, lol so happy", "Deadlock main joins the team", "Something big is coming to the team soon",
  "What an insane clutch from our player", "Happy birthday @someone, enjoy your day and see you soon",
  "Use code TEAM for 10% off", "Proud to announce a new partnership #ad",
]) {
  add(text);
  add(text, ["photo"]);
  add(text, ["video"]);
}

const out = new URL("../crates/features/tweet-watch/tests/fixtures/rules.json", import.meta.url);
writeFileSync(out, `${[...cases.values()].map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`${cases.size} cases`);
