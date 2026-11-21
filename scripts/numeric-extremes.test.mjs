// std.numeric root finders and Simpson's rule on inputs that used to return a wrong answer without an error:
//   - bisect returned Ok(NaN) for a NaN endpoint, treated a NaN midpoint as a positive sign, returned the midpoint of
//     a reversed interval as if it were a root, and reported the pole of 1/x as a root;
//   - brent had the same non-finite gaps;
//   - simpson with n < 1 returned infinity or a meaningless number.
// Run with the native compiler's interpreter; skipped when the release compiler is not built.
import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const binary = join(here, "..", "compiler", "target", "release", process.platform === "win32" ? "ostrinc.exe" : "ostrinc");
const skip = existsSync(binary) ? false : "the release compiler is not built (cargo build --release)";

const program = `import std.numeric

fn nan_fn(x: Float) -> Float { 0.0 / 0.0 }
fn linear(x: Float) -> Float { x - 0.3 }
fn pole(x: Float) -> Float { 1.0 / x }
fn nan_right(x: Float) -> Float { if x > 0.5 { 0.0 / 0.0 } else { x - 0.25 } }
fn nan_inside(x: Float) -> Float { if x > 0.4 and x < 0.6 { 0.0 / 0.0 } else { x - 0.25 } }

fn root(label: String, v: Result<Float, String>) -> Void {
    match v {
        Ok(x) => { if abs(x - 0.3) < 1.0e-9 { print(label + " root") } else { print(label + " ok " + x.to_string()) } },
        Err(m) => print(label + " error " + m),
    }
}

fn plain(label: String, v: Result<Float, String>) -> Void {
    match v {
        Ok(x) => print(label + " ok " + x.to_string()),
        Err(m) => print(label + " error " + m),
    }
}

fn main() -> Void {
    root("bisect", numeric.bisect(linear, 0.0, 1.0))
    root("bisect-reversed", numeric.bisect(linear, 1.0, 0.0))
    root("brent", numeric.brent(linear, 0.0, 1.0))
    root("brent-reversed", numeric.brent(linear, 1.0, 0.0))
    plain("bisect-nan-endpoint", numeric.bisect(linear, 0.0, 0.0 / 0.0))
    plain("bisect-nan-function", numeric.bisect(nan_fn, 0.0, 1.0))
    plain("bisect-nan-endpoint-value", numeric.bisect(nan_right, 0.0, 1.0))
    plain("brent-nan-endpoint", numeric.brent(linear, 0.0, 0.0 / 0.0))
    plain("bisect-pole", numeric.bisect(pole, -1.0, 1.0))
    plain("brent-pole", numeric.brent(pole, -1.0, 1.0))
    plain("bisect-nan-inside", numeric.bisect(nan_inside, 0.0, 1.0))
    print("simpson " + (abs(numeric.simpson(linear, 0.0, 1.0) - (0.5 - 0.3)) < 1.0e-12).to_string())
    print("simpson-n0 " + (numeric.simpson(linear, 0.0, 1.0, 0) != numeric.simpson(linear, 0.0, 1.0, 0)).to_string())
    print("simpson-negative " + (numeric.simpson(linear, 0.0, 1.0, -4) != numeric.simpson(linear, 0.0, 1.0, -4)).to_string())
}
`;

test("root finders refuse non-finite values and Simpson refuses n < 1", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-numeric-"));
  try {
    const file = join(dir, "extremes.ostrin");
    writeFileSync(file, program);
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 60_000 });
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const lines = run.stdout.replace(/\r\n/g, "\n").split("\n").filter(Boolean);
    const byLabel = new Map(lines.map((l) => [l.split(" ")[0], l]));
    for (const label of ["bisect", "bisect-reversed", "brent", "brent-reversed"]) assert.equal(byLabel.get(label), `${label} root`);
    for (const label of ["bisect-nan-endpoint", "bisect-nan-function", "bisect-nan-endpoint-value", "brent-nan-endpoint", "bisect-pole", "brent-pole", "bisect-nan-inside"]) {
      assert.match(byLabel.get(label) ?? "", new RegExp(`^${label} error `), `${label}: ${byLabel.get(label)}`);
    }
    assert.equal(byLabel.get("simpson"), "simpson true");
    assert.equal(byLabel.get("simpson-n0"), "simpson-n0 true");
    assert.equal(byLabel.get("simpson-negative"), "simpson-negative true");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
