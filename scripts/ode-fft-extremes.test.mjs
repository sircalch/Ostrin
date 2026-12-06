// std.numeric rk4, rk45 and the complex/FFT magnitudes on inputs that used to go wrong:
//   - rk45 looped forever (only accepted steps were counted) for a NaN or negative tol, an f that returns NaN, a NaN
//     initial state, or a pole in the solution; it returned the initial state without integrating when t1 < t0;
//   - rk4 reported a negative evaluation count for steps < 0;
//   - Complex.magnitude, Spectrum.magnitude and amplitude returned infinity for parts near 1e200 and 0 for parts near
//     1e-200, because the squares overflow or underflow.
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

fn decay(t: Float, y: Array<Float>) -> Array<Float> { y * (0.0 - 1.0) }
fn blow(t: Float, y: Array<Float>) -> Array<Float> { y * y }
fn nanf(t: Float, y: Array<Float>) -> Array<Float> { y * (0.0 / 0.0) }

fn show(label: String, t: Array<Float>, y: Array<Float>, evals: Int) -> Void {
    n = t.length()
    print(label + " n=" + n.to_string() + " t=" + t[n - 1].to_string() + " y=" + y[n - 1].to_string() + " evals=" + evals.to_string())
}

fn ramp(n: Int, scale: Float) -> Array<Float> {
    mut out: List<Float> = []
    for i in 0 until n {
        out.push(scale * (sin((i as Float) * 0.7) + 0.5 * ((i % 3) as Float)))
    }
    array(out)
}

fn relative(a: Float, b: Float) -> Float {
    abs(a - b) / abs(b)
}

fn worst_ratio(label: String, got: Array<Float>, reference: Array<Float>, scale: Float) -> Void {
    mut worst = 0.0
    for k in 0 until got.length() {
        r = relative(got[k] / scale, reference[k])
        if r != r { worst = r }
        else if r > worst { worst = r }
    }
    print(label + " rel=" + worst.to_string())
}

fn main() -> Void {
    one = array([1.0])
    a1 = numeric.rk4(decay, one, 0.0, 1.0, 100)
    show("rk4", a1.t, a1.y.col(0), a1.evaluations)
    a2 = numeric.rk4(decay, one, 1.0, 0.0, 100)
    show("rk4-back", a2.t, a2.y.col(0), a2.evaluations)
    a3 = numeric.rk4(decay, one, 0.0, 1.0, 0)
    show("rk4-steps0", a3.t, a3.y.col(0), a3.evaluations)
    a4 = numeric.rk4(decay, one, 0.0, 1.0, -5)
    show("rk4-steps-negative", a4.t, a4.y.col(0), a4.evaluations)
    b1 = numeric.rk45(decay, one, 0.0, 1.0)
    show("rk45", b1.t, b1.y.col(0), b1.evaluations)
    b2 = numeric.rk45(decay, one, 1.0, 0.0)
    show("rk45-back", b2.t, b2.y.col(0), b2.evaluations)
    b3 = numeric.rk45(decay, one, 1.0, 1.0)
    show("rk45-same", b3.t, b3.y.col(0), b3.evaluations)
    b4 = numeric.rk45(decay, one, 0.0, 1.0, 0.0 / 0.0)
    show("rk45-tol-nan", b4.t, b4.y.col(0), b4.evaluations)
    b5 = numeric.rk45(decay, one, 0.0, 1.0, -1.0)
    show("rk45-tol-negative", b5.t, b5.y.col(0), b5.evaluations)
    b6 = numeric.rk45(nanf, one, 0.0, 1.0)
    show("rk45-nan-function", b6.t, b6.y.col(0), b6.evaluations)
    b7 = numeric.rk45(decay, array([0.0 / 0.0]), 0.0, 1.0)
    show("rk45-nan-state", b7.t, b7.y.col(0), b7.evaluations)
    b8 = numeric.rk45(blow, one, 0.0, 2.0)
    show("rk45-pole", b8.t, b8.y.col(0), b8.evaluations)
    b9 = numeric.rk45(decay, one, 0.0, 1.0 / 0.0, 1.0e-8, 50)
    show("rk45-infinite-end", b9.t, b9.y.col(0), b9.evaluations)
    b10 = numeric.rk45(decay, one, 0.0, 1.0, 1.0e-8, 5)
    show("rk45-max-steps", b10.t, b10.y.col(0), b10.evaluations)

    base_mag = numeric.fft(ramp(8, 1.0)).magnitude()
    worst_ratio("magnitude-1e200", numeric.fft(ramp(8, 1.0e200)).magnitude(), base_mag, 1.0e200)
    worst_ratio("magnitude-1e-200", numeric.fft(ramp(8, 1.0e-200)).magnitude(), base_mag, 1.0e-200)
    base_amp = numeric.amplitude(numeric.fft(ramp(8, 1.0)))
    worst_ratio("amplitude-1e200", numeric.amplitude(numeric.fft(ramp(8, 1.0e200))), base_amp, 1.0e200)
    worst_ratio("amplitude-1e-200", numeric.amplitude(numeric.fft(ramp(8, 1.0e-200))), base_amp, 1.0e-200)
    print("complex-1e200 rel=" + relative(numeric.complex(3.0e200, 4.0e200).magnitude(), 5.0e200).to_string())
    print("complex-1e-200 rel=" + relative(numeric.complex(3.0e-200, 4.0e-200).magnitude(), 5.0e-200).to_string())
    print("complex-normal " + (numeric.complex(3.0, 4.0).magnitude() == 5.0).to_string())
    print("complex-normal-bits " + (numeric.complex(1.0, 1.0).magnitude() == sqrt(2.0)).to_string())
    print("complex-inf " + (numeric.complex(1.0 / 0.0, 1.0).magnitude() == 1.0 / 0.0).to_string())
    nan_mag = numeric.complex(0.0 / 0.0, 1.0).magnitude()
    print("complex-nan " + (nan_mag != nan_mag).to_string())
}
`;

function parse(stdout) {
  const rows = new Map();
  for (const line of stdout.split(/\r?\n/).filter(Boolean)) {
    const label = line.split(" ")[0];
    const fields = Object.fromEntries([...line.matchAll(/(\w+)=(\S+)/g)].map((m) => [m[1], Number(m[2])]));
    rows.set(label, { line, ...fields });
  }
  return rows;
}

test("rk4, rk45 and the complex magnitudes behave on non-finite and extreme input", { skip }, () => {
  const dir = mkdtempSync(join(tmpdir(), "ostrin-ode-fft-"));
  try {
    const file = join(dir, "extremes.ostrin");
    writeFileSync(file, program);
    // The old rk45 never returned for several of these cases, so the timeout is part of the assertion.
    const run = spawnSync(binary, ["--run", file], { encoding: "utf8", timeout: 90_000 });
    assert.equal(run.error, undefined, "the program did not finish in time: " + run.error);
    assert.equal(run.status, 0, run.stderr + run.stdout);
    const rows = parse(run.stdout);
    const row = (label) => rows.get(label) ?? assert.fail("no line for " + label);

    // Healthy runs: accurate, forwards and backwards.
    assert.ok(Math.abs(row("rk4").y - Math.exp(-1)) < 1e-9, row("rk4").line);
    assert.ok(Math.abs(row("rk4-back").y - Math.E) < 1e-8, row("rk4-back").line);
    assert.ok(Math.abs(row("rk45").y / Math.exp(-1) - 1) < 1e-7, row("rk45").line);
    assert.equal(row("rk45-back").t, 0, row("rk45-back").line);
    assert.ok(Math.abs(row("rk45-back").y / Math.E - 1) < 1e-7, row("rk45-back").line);
    assert.equal(row("rk45-same").n, 1);

    // No step to take: the initial state only, and a sane evaluation count.
    for (const label of ["rk4-steps0", "rk4-steps-negative"]) {
      assert.equal(row(label).n, 1, row(label).line);
      assert.equal(row(label).evals, 0, row(label).line);
    }
    // No acceptable step: the initial state only, without burning evaluations on a NaN tolerance.
    for (const label of ["rk45-tol-nan", "rk45-tol-negative", "rk45-infinite-end"]) {
      assert.equal(row(label).n, 1, row(label).line);
      assert.equal(row(label).evals, 0, row(label).line);
    }
    // A step that can never meet the tolerance ends the solution early instead of looping.
    for (const label of ["rk45-nan-function", "rk45-nan-state"]) {
      assert.equal(row(label).n, 1, row(label).line);
      assert.equal(row(label).t, 0, row(label).line);
    }
    assert.ok(row("rk45-pole").t < 2 && row("rk45-pole").n > 1, row("rk45-pole").line);
    // max_steps accepted steps at most (plus the initial point).
    assert.ok(row("rk45-max-steps").n <= 6 && row("rk45-max-steps").t < 1, row("rk45-max-steps").line);

    // Magnitudes at extreme scale agree with the unit-scale result.
    for (const label of ["magnitude-1e200", "magnitude-1e-200", "amplitude-1e200", "amplitude-1e-200", "complex-1e200", "complex-1e-200"]) {
      assert.ok(row(label).rel < 1e-12, row(label).line);
    }
    // The ordinary range is untouched, and non-finite parts keep their IEEE results.
    for (const label of ["complex-normal", "complex-normal-bits", "complex-inf", "complex-nan"]) {
      assert.equal(row(label).line, label + " true");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
