#!/usr/bin/env bun
/**
 * Frontend coverage gate.
 *
 * `scripts/test-coverage.ts` runs the normal suites and the isolated
 * `*.case.ts` suites in one coverage session, so this report covers app code
 * only (test files and the case fixtures are excluded in `bunfig.toml`).
 *
 * Bun's built-in `coverageThreshold` is enforced *per file* — with
 * intentionally untested modules (main.ts, window chrome, etc.) that would
 * fail no matter what the overall number is. This script enforces the
 * project-wide floors instead: a regression in total line or function
 * coverage fails the build.
 *
 * Note: the "All files" row in Bun's text reporter is the *unweighted* mean
 * of per-file percentages, so it reads higher than the weighted total this
 * gate enforces. The lcov counters are the source of truth here.
 *
 * Thresholds are a ratchet: they sit just below the measured baseline. When
 * coverage rises, raise them; never lower them to make a red build green.
 */

export interface CoverageTotals {
  lines: { hit: number; found: number; pct: number };
  functions: { hit: number; found: number; pct: number };
}

export interface Thresholds {
  lines: number;
  functions: number;
}

/** Floors are percentages in the 0–100 range, matching `bun test` output. */
export const DEFAULT_THRESHOLDS: Thresholds = {
  lines: 80,
  functions: 79,
};

const pct = (hit: number, found: number) => (found === 0 ? 100 : (hit / found) * 100);

/** Sum the LF/LH (lines) and FNF/FNH (functions) counters from an lcov report. */
export function summarizeLcov(lcov: string): CoverageTotals {
  let lineHit = 0;
  let lineFound = 0;
  let fnHit = 0;
  let fnFound = 0;

  for (const line of lcov.split(/\r?\n/)) {
    if (line.startsWith("LH:")) lineHit += Number(line.slice(3));
    else if (line.startsWith("LF:")) lineFound += Number(line.slice(3));
    else if (line.startsWith("FNH:")) fnHit += Number(line.slice(4));
    else if (line.startsWith("FNF:")) fnFound += Number(line.slice(4));
  }

  return {
    lines: { hit: lineHit, found: lineFound, pct: pct(lineHit, lineFound) },
    functions: { hit: fnHit, found: fnFound, pct: pct(fnHit, fnFound) },
  };
}

export function checkThresholds(
  totals: CoverageTotals,
  thresholds: Thresholds = DEFAULT_THRESHOLDS,
): string[] {
  const failures: string[] = [];
  if (totals.lines.pct < thresholds.lines) {
    failures.push(
      `line coverage ${totals.lines.pct.toFixed(2)}% is below the ${thresholds.lines}% floor`,
    );
  }
  if (totals.functions.pct < thresholds.functions) {
    failures.push(
      `function coverage ${totals.functions.pct.toFixed(2)}% is below the ${thresholds.functions}% floor`,
    );
  }
  return failures;
}

async function main() {
  const reportPath = process.argv[2] ?? "coverage/lcov.info";
  const thresholds: Thresholds = { ...DEFAULT_THRESHOLDS };
  for (const arg of process.argv.slice(3)) {
    const [key, raw] = arg.split("=");
    if ((key === "lines" || key === "functions") && raw !== undefined) {
      thresholds[key] = Number(raw);
    }
  }

  const file = Bun.file(reportPath);
  if (!(await file.exists())) {
    console.error(`coverage gate: ${reportPath} not found — run \`bun test --coverage\` first`);
    process.exit(1);
  }

  const totals = summarizeLcov(await file.text());
  console.log(
    `coverage gate: lines ${totals.lines.pct.toFixed(2)}% (${totals.lines.hit}/${totals.lines.found}), ` +
      `functions ${totals.functions.pct.toFixed(2)}% (${totals.functions.hit}/${totals.functions.found})`,
  );

  const failures = checkThresholds(totals, thresholds);
  if (failures.length > 0) {
    for (const failure of failures) console.error(`coverage gate: FAIL — ${failure}`);
    process.exit(1);
  }
  console.log(
    `coverage gate: OK — floors are ${thresholds.lines}% lines / ${thresholds.functions}% functions`,
  );
}

if (import.meta.main) {
  await main();
}
