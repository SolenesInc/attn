/** Compares the view bench's headline numbers of two passes, as D7 of the view plot (s-2cma0z) asks: two baseline passes
 * give the spread, and a round's pass against the one before shows which numbers moved by more than it. Run it as
 * `bun scripts/agent-bench/instance/spread.ts <runs folder> <runs folder>`, each a folder `bench.ts` printed after "runs:".
 * Tuned and held-out briefs count apart (D8). */
import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"
import { BRIEFS } from "../views/briefs.ts"
import { headline, RUBRIC_VERSION } from "./views.ts"

const folders = process.argv.slice(2)
if (folders.length !== 2) {
  console.error("usage: bun scripts/agent-bench/instance/spread.ts <runs folder> <runs folder>")
  process.exit(2)
}
const heldOut = new Set(BRIEFS.filter((b) => b.heldOut).map((b) => b.id))
/** A pass judged again on this rubric (bench.ts --rejudge) compares by that judging. */
const resultsOf = (folder: string) => [`results-rubric${RUBRIC_VERSION}.json`, "results.json"].map((f) => join(folder, f)).find((f) => existsSync(f))!
const passes = folders.map((folder) => JSON.parse(readFileSync(resultsOf(folder), "utf8")).results.filter((r: any) => r.view))
const numbers = [
  { name: "outcome passes", of: (h: ReturnType<typeof headline>) => h.outcome * 100, unit: "%", gap: " pt" },
  { name: "discovery passes", of: (h: ReturnType<typeof headline>) => (h.discoveryRuns === 0 ? Number.NaN : h.discovery * 100), unit: "%", gap: " pt" },
  { name: "median requests", of: (h: ReturnType<typeof headline>) => h.requests, unit: "", gap: "" },
  { name: "mean rubric score", of: (h: ReturnType<typeof headline>) => h.rubric, unit: "", gap: "" },
]
const show = (x: number, unit: string) => (Number.isNaN(x) ? "-" : `${+x.toFixed(2)}${unit}`)
const lines = ["| briefs | number | first pass | second pass | difference |", "|---|---|---|---|---|"]
for (const [group, keep] of [["tuned", (r: any) => !heldOut.has(r.view.brief)], ["held out", (r: any) => heldOut.has(r.view.brief)]] as const) {
  const [a, b] = passes.map((results) => headline(results.filter(keep)))
  if (a!.runs + b!.runs === 0) continue
  for (const n of numbers) {
    const [x, y] = [n.of(a!), n.of(b!)]
    lines.push(`| ${group} (${a!.runs} and ${b!.runs} runs) | ${n.name} | ${show(x, n.unit)} | ${show(y, n.unit)} | ${show(Math.abs(y - x), n.gap)} |`)
  }
}
console.log(`First pass: ${folders[0]}\nSecond pass: ${folders[1]}\n\n${lines.join("\n")}`)
