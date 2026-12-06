// Fixed-seed fuzz of the notebook model (website/workbench-notebook.js). Invariants:
//   1. hasMainDefinition agrees with the compiler on sources full of comments, strings and character literals that
//      mention `fn main()` without defining it (the compiler is the reference: it runs main or says there is none);
//   2. a document built through the model, with runs fitted by fitRunToDocument, is always valid, serializes, and reads
//      back identically; the fitted run is never larger than the document limit allows;
//   3. dependencyProblems agrees with validateNotebook, and a dependency list that passes never makes hashing or planning throw.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as nb from "../website/workbench-notebook.js";

const here = dirname(fileURLToPath(import.meta.url));
const binary = join(here, "..", "compiler", "target", "release", process.platform === "win32" ? "ostrinc.exe" : "ostrinc");
const available = existsSync(binary);
const sha = async (text) => createHash("sha256").update(text, "utf8").digest("hex");
const now = "2026-11-20T10:00:00.000Z";

function random(seed) {
  let state = seed >>> 0 || 1;
  const rnd = () => (state = (Math.imul(state, 1664525) + 1013904223) >>> 0) / 2 ** 32;
  const int = (n) => Math.floor(rnd() * n);
  const pick = (xs) => xs[int(xs.length)];
  return { rnd, int, pick };
}

const TRICKY = ["fn main()", "// x", "/* y", "*/", '"', "\\", "'", "main", "fn", "{", "}", "(", ")"];

function helperSource({ rnd, int, pick }) {
  const payload = () => Array.from({ length: 1 + int(4) }, () => pick(TRICKY)).join(" ");
  const inString = (t) => t.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", " ");
  const lineComment = () => "// " + payload();
  const blockComment = () => "/* " + payload().replaceAll("*/", "* /") + (rnd() < 0.5 ? "\n fn main() \n" : "") + " */";
  const lines = [];
  for (let i = 0, n = int(4); i < n; i += 1) lines.push(pick([lineComment, blockComment])());
  lines.push("pub fn helper() -> Int {");
  for (let i = 0, n = int(4); i < n; i += 1) {
    const k = int(4);
    if (k === 0) lines.push("    " + lineComment());
    else if (k === 1) lines.push("    " + blockComment().replaceAll("\n", " "));
    else if (k === 2) lines.push(`    print("${inString(payload())}")`);
    else lines.push("    c = " + pick(["'\"'", "'\\''", "'x'", "'/'"]));
  }
  lines.push("    2", "}");
  return { lines, lineComment, blockComment };
}

test("hasMainDefinition agrees with the compiler", { skip: available ? false : "the release compiler is not built" }, () => {
  const r = random(7);
  const dir = mkdtempSync(join(tmpdir(), "ostrin-nb-fuzz-"));
  let compared = 0;
  try {
    for (let i = 0; i < 80; i += 1) {
      const { lines, lineComment, blockComment } = helperSource(r);
      if (r.rnd() < 0.5) {
        const at = r.rnd() < 0.5 ? lines.length : 0;
        const head = r.pick(["", lineComment(), blockComment().replaceAll("\n", " ")]);
        lines.splice(at, 0, head, r.pick(["fn main() -> Void {", "fn  main  ( ) -> Void {", "fn /* entry */ main() -> Void {"]), "    print(helper().to_string())", "}");
      }
      const source = lines.join("\n") + "\n";
      const file = join(dir, `p${i}.ostrin`);
      writeFileSync(file, source);
      const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 30_000 });
      const text = run.stdout + run.stderr;
      if (/parse error|OSTRIN-E00|error\(es\) de análisis/i.test(text)) continue; // not a valid program: nothing to compare
      const said = /no 'main' function found/.test(text);
      const compilerHasMain = run.status === 0 ? true : said ? false : null;
      if (compilerHasMain === null) continue; // failed for another reason
      compared += 1;
      assert.equal(nb.hasMainDefinition(source), compilerHasMain, `the model and the compiler disagree on:\n${source}`);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  assert.ok(compared >= 40, `only ${compared} sources were compared: the generator no longer produces valid programs`);
});

const svg = (n) => `<svg xmlns="http://www.w3.org/2000/svg">${"x".repeat(n)}</svg>`;

function randomRun({ rnd, int }) {
  const tables = Array.from({ length: int(12) }, (_, i) => ({ title: "t" + i, csv: "a,b\n" + "1,2\n".repeat(1 + int(rnd() < 0.2 ? 40000 : 5)) }));
  const figures = Array.from({ length: int(6) }, () => svg(rnd() < 0.3 ? 1_000_000 + int(1_500_000) : int(5000)));
  const kept = nb.recordableOutputs({ tables, figures });
  const stdout = "o".repeat(int(rnd() < 0.2 ? 200_000 : 200)) + (kept.notes.length ? "\n" + kept.notes.join("\n") + "\n" : "");
  return { hash: "a".repeat(64), state: "completed", startedAt: now, durationMs: int(1000), exitCode: 0, stdout, stderr: "", tables: kept.tables, figures: kept.figures, results: null, resultsRejected: null, error: null };
}

for (const seed of [3, 99]) {
  test(`a document built from fitted runs is valid, saves and reads back (seed ${seed})`, async () => {
    const r = random(seed);
    for (let k = 0; k < 8; k += 1) {
      let doc = nb.createNotebook({ title: "fuzz" + k, now });
      for (let i = 0, n = 1 + r.int(8); i < n; i += 1) doc = nb.addCell(doc, r.rnd() < 0.8 ? "code" : "text", { source: "x".repeat(r.int(r.rnd() < 0.2 ? 60000 : 100)) });
      for (const id of doc.cells.filter((c) => c.kind === "code").map((c) => c.id)) {
        const record = randomRun(r);
        const fitted = nb.fitRunToDocument(doc, id, record);
        if (fitted === null) continue; // nothing fits: the page tells the user instead of storing it
        const next = { ...doc, runs: { ...doc.runs, [id]: fitted } };
        assert.deepEqual(nb.validateNotebook(next), [], "fitRunToDocument produced a document that does not validate");
        doc = next;
      }
      assert.deepEqual(nb.validateNotebook(doc), []);
      const text = nb.serializeNotebook(doc);
      assert.equal(JSON.stringify(nb.parseNotebook(text)), JSON.stringify(doc), "a saved document reads back differently");
      assert.equal(JSON.stringify(await nb.cellHashes(doc, sha)), JSON.stringify(await nb.cellHashes(JSON.parse(JSON.stringify(doc)), sha)), "hashes are not deterministic");
    }
  });
}

test("dependencyProblems agrees with validateNotebook and accepted lists never break hashing or planning", async () => {
  const r = random(5);
  for (let k = 0; k < 40; k += 1) {
    let doc = nb.createNotebook({ title: "deps", now });
    for (let i = 0, n = 2 + r.int(5); i < n; i += 1) doc = nb.addCell(doc, r.rnd() < 0.85 ? "code" : "text", { source: `fn helper() -> Int {\n    ${r.int(3)}\n}\n` });
    const ids = doc.cells.map((c) => c.id).concat(["missing"]);
    for (let step = 0; step < 10; step += 1) {
      const target = r.pick(doc.cells).id;
      const list = Array.from({ length: r.int(4) }, () => r.pick(ids));
      const problems = nb.dependencyProblems(doc, target, list);
      const next = nb.setDeps(doc, target, list);
      assert.equal(problems.length === 0, nb.validateNotebook(next).length === 0, `disagreement for ${JSON.stringify({ target, list, problems })}`);
      if (problems.length === 0) {
        await nb.cellHashes(next, sha);
        for (const c of next.cells) if (c.kind === "code") nb.planRun(next, c.id);
        doc = next;
      }
    }
  }
});
