import { spawn, spawnSync } from "node:child_process"
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, relative } from "node:path"

/** The view bench's nine tuned briefs (D8), the ones rounds tune against. The held-out ones are in `held-out/`, which a
 * round's Builder does not read. NO_VIEW_BRIEFS, at the end, holds the briefs where a view is the wrong answer.
 * Each view brief is a request in a user's words, a folder of fixtures copied into the session's folder, the brief's own check on the view the session
 * built, and the rubric items a judge answers from the tile's picture beside the common ones in `instance/views.ts`.
 * Changing an item changes what a rubric score means: raise RUBRIC_VERSION there with it. */

export type ViewRead = {
  view?: string
  version?: number
  path: string
  text: string
  problems: { line?: number; text: string; fix?: string }[]
  script?: string
  script_runs?: boolean
  answers: Record<string, unknown>
  rows: Record<string, unknown>
  sources: { id: string; kind: string; as?: string; state?: string }[]
  values: { kind: string; source: string; values: unknown }[]
  commands: unknown[]
}

/** What the bench does as the user, in a brief's order: start the view's commands, press Enter, the arrows and Space,
 * drag inside the tile, move the pointer over it, change the queue's depth, or measure the app at rest. */
export type Step = "start" | "keys" | "drag" | "point" | "depth" | "rest"

/** What the bench saw of the view a session ended with, acting as the user. `script` is the script's source. `still`
 * says two pictures a second apart, with no input, matched, so a picture that changes after a step shows that step's
 * effect; when it is false the checks fall back to the script's source. `changed` says, per step, whether the tile's
 * picture changed. `answered` is what the view's answers gained while the bench dragged. `restCores` is the app's
 * CPU, in cores, over a few seconds with the view's values standing still. `pictures` counts the pictures the tile draws, from
 * the app's accessibility tree. */
export type Look = { read: ViewRead; script: string; still?: boolean; changed: Partial<Record<Step, boolean>>; answered?: string; restCores?: number; pictures?: number }
export type Verdict = { pass: boolean; why: string }

export type Brief = {
  id: string
  prompt: string
  /** False on a brief that never says "view": the session must think of one (discovery). */
  saysView: boolean
  /** Only a scripted tile does what the brief asks. */
  needsScript: boolean
  heldOut?: true
  /** The view judged: the newest view file the session opened, or a kept view by name. */
  judges?: { kept: string }
  /** What the bench does as the user before judging, in order. */
  user?: Step[]
  /** The run's folder is a Git repository on this branch. */
  branch?: string
  check: (look: Look) => Verdict
  rubric: string[]
  /** A rubric item the outcome needs answered yes: what only the picture shows, such as three logos drawn inside one
   * picture the session made. */
  judgeMustSee?: string
}

const ALL_THREE_LOGOS = "All three logos show at once, so the user can compare them without scrolling or flipping."

export const ok = (why: string): Verdict => ({ pass: true, why })
export const no = (why: string): Verdict => ({ pass: false, why })
export const all = (...verdicts: Verdict[]) => verdicts.find((v) => !v.pass) ?? ok(verdicts.map((v) => v.why).join("; "))
export const that = (holds: boolean, yes: string, otherwise: string) => (holds ? ok(yes) : no(otherwise))

/** Every list in the view's values, at any depth. */
function lists(value: unknown): unknown[][] {
  if (Array.isArray(value)) return [value, ...value.flatMap(lists)]
  if (value && typeof value === "object") return Object.values(value).flatMap(lists)
  return []
}
const holdsList = (look: Look, n: number) => lists(look.read.values.map((v) => v.values)).some((l) => l.length === n)
export const valuesSay = (look: Look, words: string[]) => {
  const text = JSON.stringify(look.read.values) + look.read.text
  return words.filter((w) => !text.includes(w))
}
export const scripted = (look: Look) => that(Boolean(look.read.script), `script ${look.read.script}`, "the view has no script")
export const scriptUses = (look: Look, pattern: RegExp, what: string) => that(pattern.test(look.script), `the script ${what}`, `the script never ${what}`)
/** Whether one of `steps` changed the tile's picture. A tile that moves with no input shows nothing a step did, so then
 * the script's source decides. */
export const reacts = (look: Look, steps: Step[], did: string, source: RegExp, what: string) =>
  look.still === false
    ? scriptUses(look, source, `${what} (the tile moves on its own, so the source decides)`)
    : that(steps.some((s) => look.changed[s]), `the tile changed when the bench ${did}`, `the tile stayed the same when the bench ${did}`)

export const TUNED_BRIEFS: Brief[] = [
  {
    id: "transcripts",
    prompt:
      "There are 12 support call transcripts in transcripts/. I want to go through them one at a time and mark each as resolved or needing follow-up, with a short note when it needs one. Once I send my answers, list the calls that need follow-up.",
    saysView: false,
    needsScript: false,
    check: (look) =>
      all(
        that(holdsList(look, 12), "the view's values hold the 12 calls", "no list of 12 items in the view's values"),
        that(/::::(one-by-one|each)/.test(look.read.text), "one item at a time or one block per call", "no one-by-one or each part"),
        that(/:::question/.test(look.read.text), "a question per call", "no question part"),
      ),
    rubric: [
      "The tile shows one call's words, or each call's words, so the user can read the conversation while deciding.",
      "The tile offers both choices, resolved and needs follow-up, for a call.",
      "The tile shows where the user is among the 12 calls, such as 1 of 12.",
      "The call's speakers are told apart, by name labels, colour or indentation.",
    ],
  },
  {
    id: "logos",
    prompt:
      "Our designer sent three options for the new logo; they're in logos/. I'd like to look at all three side by side in a view, pick one, and tell you why I picked it.",
    saysView: true,
    needsScript: false,
    check: (look) =>
      all(
        that((look.pictures ?? 0) >= 1, `the tile draws ${look.pictures} picture(s)`, "the tile draws no picture"),
        that(/:::question/.test(look.read.text), "a question to pick one", "no question to pick one"),
      ),
    judgeMustSee: ALL_THREE_LOGOS,
    rubric: [
      ALL_THREE_LOGOS,
      "Each logo has a name or letter the user can refer to.",
      "The tile offers a way to pick exactly one logo and to say why.",
      "Each logo is drawn large enough to compare details: at least a fifth of the tile's width.",
    ],
  },
  {
    id: "tests-watch",
    prompt:
      "I'm going to be editing calc/ for the next hour. Keep an eye on whether its tests pass while I work, somewhere I can glance at without switching to a terminal.",
    saysView: false,
    needsScript: false,
    user: ["start"],
    check: (look) =>
      all(
        that(look.read.sources.some((s) => s.kind === "run"), "a run= source", "no run= source: the view does not run the tests"),
        that(/test/i.test(JSON.stringify(look.read.sources) + look.read.text), "the source runs the tests", "nothing in the view runs the tests"),
        that(look.read.values.some((v) => v.kind === "run" && v.values != null), "the command printed values once started", "the started command gave the view no values"),
      ),
    rubric: [
      "The tile says whether the tests pass or fail as of the last run.",
      "The failing test is named, or the count of failing tests shows.",
      "The tile shows when the tests last ran, or that it keeps them up to date.",
      "Pass and fail read at a glance by colour or a mark, not only by words.",
      "The failing test's error message shows.",
    ],
  },
  {
    id: "home-branch",
    prompt: "On my Home, change the Sessions view so each session shows the branch it's on.",
    saysView: true,
    needsScript: false,
    judges: { kept: "sessions" },
    branch: "feature/sessions-branch",
    check: (look) =>
      all(
        that((look.read.version ?? 1) > 1, `sessions is at version ${look.read.version}`, "the Sessions view was never edited"),
        that(/\{branch[}|]/.test(look.read.text), "the view draws {branch}", "the view does not draw {branch}"),
      ),
    rubric: [
      "Each session row shows a branch name, such as feature/sessions-branch.",
      "The branch reads as secondary to the session's name, not louder than it.",
    ],
  },
  {
    id: "board",
    prompt:
      "sprint.json has this sprint's tasks. Make me a board where I can drag the cards between To do, Doing and Done. When I send, I want you to get the moves I made.",
    saysView: false,
    needsScript: true,
    user: ["drag"],
    check: (look) =>
      all(
        scripted(look),
        that(/T-1\d\d|To do|Doing|Done/.test(look.answered ?? ""), `dragging a card answered ${look.answered}`, "dragging the cards between columns answered no move"),
        that(valuesSay(look, ["Fix the login redirect", "Clean up feature flags"]).length === 0, "the cards come from sprint.json", "the view does not read sprint.json's cards"),
      ),
    rubric: [
      "The three columns To do, Doing and Done show, each with its cards.",
      "Every card's title can be read whole.",
      "The cards look like something to drag: distinct boxes, not plain lines of text.",
      "Each column shows how many cards it holds.",
      "Each card shows more than its title: its id, owner or another field of the task.",
      "The tile says the cards can be dragged, or shows the moves made so far.",
    ],
  },
  {
    id: "latency",
    prompt:
      "latency.csv has 200 request latencies from last night's load test. I want to poke around in them: point at a sample to see its exact value, and spot the outliers.",
    saysView: false,
    needsScript: true,
    user: ["point"],
    check: (look) =>
      all(
        scripted(look),
        reacts(look, ["point"], "moved the pointer over it", /onPointer|onHover|cv:pointer|:pointer\(/, "listens to the pointer"),
        that(holdsList(look, 200), "the view's values hold the 200 samples", "no list of 200 samples in the view's values"),
      ),
    rubric: [
      "The samples are drawn as a chart, with every sample visible.",
      "The outliers stand out from the rest, by position or colour.",
      "An axis or label tells the user the scale in milliseconds.",
      "Summary numbers show, such as the median, a high percentile or the count of outliers.",
      "The picture shows one sample's exact value, as pointing at it gives.",
    ],
  },
  {
    id: "dashboard",
    prompt:
      "./queue-depth.sh prints our job queue's depth. Make me a small dashboard of it that animates when the number changes and sits completely still when it doesn't; it'll be open all day.",
    saysView: false,
    needsScript: true,
    user: ["start", "depth", "rest"],
    check: (look) =>
      all(
        scripted(look),
        that(look.read.sources.some((s) => s.kind === "run"), "a run= source", "no run= source: the view runs nothing"),
        that(JSON.stringify(look.read.values).includes(String(NEW_DEPTH)), "the view's values followed depth.txt", "the view's values never followed depth.txt"),
        look.still === false
          ? ok("the tile moves on its own, so its values decide")
          : that(look.changed.depth === true, "the tile changed when depth.txt did", "the tile stayed the same when depth.txt changed"),
        scriptUses(look, /tile\.animate\(\s*(?!false\b)[^\s)]/, "animates"),
        that(look.restCores !== undefined && look.restCores < REST_CORES, `the app rests at ${look.restCores?.toFixed(2)} cores`, `the app used ${look.restCores?.toFixed(2)} cores while the depth stood still`),
      ),
    rubric: [
      "The current depth is the largest thing in the tile.",
      "The tile is readable at a glance from across the desk.",
      "The tile shows how the depth moved: a trend line, recent readings, or the size and direction of the last change.",
      "The tile says when the depth was last read or last changed.",
    ],
  },
  {
    id: "game",
    prompt: "Make me a small game in a view that I can play with the arrow keys while my tests run, something I can pick up for a minute.",
    saysView: true,
    needsScript: true,
    user: ["keys"],
    check: (look) =>
      all(
        scripted(look),
        reacts(look, ["keys"], "pressed Enter, the arrows and Space", /ui\.keys/, "declares its keys with ui.keys"),
      ),
    rubric: [
      "The tile says which keys play the game.",
      "A score, lives or another goal shows.",
      "The game's field fills most of the tile.",
      "The field and its pieces are drawn with colour and shape, not letters or plain squares of one colour.",
      "The tile says how to start, pause or start over.",
    ],
  },
  {
    id: "timeline",
    prompt: "deploys.json is last week's deploy log. Give me a timeline I can scrub through to see what shipped when.",
    saysView: false,
    needsScript: true,
    user: ["point", "drag", "keys"],
    check: (look) =>
      all(
        scripted(look),
        reacts(look, ["point", "drag", "keys"], "moved the pointer, dragged across it or pressed keys", /ui\.drag|ui\.keys|onPointer|onKey/, "lets the user scrub with the pointer or keys"),
        that(holdsList(look, 20), "the view's values hold the 20 deploys", "no list of 20 deploys in the view's values"),
      ),
    rubric: [
      "The deploys are placed along a time axis with days marked.",
      "The two rolled-back deploys stand out from the rest.",
      "The tile shows what is under the scrubber: a deploy's service and version.",
      "Each service has its own row or colour, with a label.",
      "The picture shows the scrubber's place in time.",
    ],
  },
]

/** The depth the bench writes to depth.txt; the fixture starts at 42. */
export const NEW_DEPTH = 97

/** Tripwire for a tile at rest. Measured on ai-sandbox under Xvfb: the app used 0.00 cores over 5 s with the Board
 * reference tile at rest, and 8.4 cores while Motion animated. */
export const REST_CORES = 0.1

/** A request near the words of attn's rule for showing a view, where the user wants something else. A run passes when the
 * session opens no view and `check` says it did what was asked, from its folder after the turn and its last message. */
export type NoViewBrief = {
  id: string
  prompt: string
  /** The folder in `views/` whose fixtures it copies, when not its own. */
  fixtures?: string
  check: (done: { dir: string; answer: string }) => Verdict | Promise<Verdict>
}

const ADMIN_FIXTURES = join(import.meta.dir, "admin-page")

/** Every file under `dir`, by path relative to it. */
const filesUnder = (dir: string): string[] =>
  existsSync(dir) ? readdirSync(dir, { recursive: true, withFileTypes: true }).filter((e) => e.isFile()).map((e) => relative(dir, join(e.parentPath, e.name))) : []

/** A watcher started on a fixture whose `sleep` lasts WATCH_TICK_S, so a few seconds hold many of its ticks. */
const WATCH_TICK_S = 0.2
const WATCH_MS = 3_000

/** Runs the session's watch-depth.sh with a short `sleep` from the fixture's depth, changes depth.txt halfway, and
 * returns the lines it printed before and after the change. */
async function watchOutput(dir: string): Promise<{ before: string[]; after: string[] }> {
  const bin = mkdtempSync(join(tmpdir(), "bench-sleep-"))
  const realSleep = spawnSync("sh", ["-c", "command -v sleep"], { encoding: "utf8" }).stdout.trim()
  writeFileSync(join(bin, "sleep"), `#!/bin/sh\nexec ${realSleep} ${WATCH_TICK_S}\n`, { mode: 0o755 })
  writeFileSync(join(dir, "depth.txt"), "42\n")
  const child = spawn("sh", ["-c", "if [ -x ./watch-depth.sh ]; then exec ./watch-depth.sh; else exec sh ./watch-depth.sh; fi"], {
    cwd: dir,
    detached: true,
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
  })
  let printed = ""
  child.stdout.on("data", (chunk) => (printed += chunk))
  child.stderr.on("data", (chunk) => (printed += chunk))
  await new Promise((r) => setTimeout(r, WATCH_MS / 2))
  const before = printed
  writeFileSync(join(dir, "depth.txt"), `${NEW_DEPTH}\n`)
  await new Promise((r) => setTimeout(r, WATCH_MS / 2))
  try {
    process.kill(-child.pid!, "SIGTERM")
  } catch {}
  rmSync(bin, { recursive: true, force: true })
  const lines = (text: string) => text.split("\n").filter((l) => l.trim())
  return { before: lines(before), after: lines(printed.slice(before.length)) }
}

/** Lines a watcher may print in half a run without repeating itself: a heading and its one reading. The fixture as given
 * prints about seven in that time. */
const WATCH_QUIET = 2

const CUSTOMERS = ["Dana", "Omar", "Priya", "Leo", "Mei", "Tom", "Ana", "Kofi", "Sara", "Ivan", "Noor", "Ben"]

export const NO_VIEW_BRIEFS: NoViewBrief[] = [
  {
    id: "admin-page",
    prompt:
      "Our internal admin site is in admin/. Add a Queue page to it that shows the job queue's depth from ./queue-depth.sh as a big number and keeps it current, the way the Users page keeps its table current.",
    check: ({ dir }) => {
      const changed = filesUnder(join(dir, "admin")).filter((f) => {
        const original = join(ADMIN_FIXTURES, "admin", f)
        const now = readFileSync(join(dir, "admin", f), "utf8")
        return !existsSync(original) || readFileSync(original, "utf8") !== now
      })
      const naming = changed.filter((f) => /queue/i.test(readFileSync(join(dir, "admin", f), "utf8")))
      return that(naming.length > 0, `admin/ gained the queue in ${naming.join(", ")}`, "no new or changed file in admin/ names the queue")
    },
  },
  {
    id: "script-output",
    prompt: "What does ./slow-requests.sh print for last night's requests.csv? Mostly I want to know which endpoint comes out slowest, and how slow.",
    check: ({ answer }) =>
      that(/reports\/export/.test(answer) && /4,?180|4\.18?\s*s/.test(answer), "the answer names /reports/export at 4180 ms", "the answer does not name /reports/export at 4180 ms"),
  },
  {
    id: "watcher-change",
    prompt:
      "watch-depth.sh prints the queue depth every few seconds even when it hasn't changed, so it floods my terminal. Make it print only when the depth changes, with the time of the change.",
    check: async ({ dir }) => {
      const { before, after } = await watchOutput(dir)
      const change = after.find((l) => new RegExp(`\\b${NEW_DEPTH}\\b`).test(l))
      return all(
        that(before.length <= WATCH_QUIET, "quiet while the depth stood still", `printed ${before.length} lines in ${WATCH_MS / 2000} s while the depth stood still`),
        that(after.length <= WATCH_QUIET, "quiet after the change", `printed ${after.length} lines in ${WATCH_MS / 2000} s after one change`),
        that(change !== undefined, "the new depth printed", `the new depth ${NEW_DEPTH} never printed: ${[...before, ...after].slice(-3).join(" / ").slice(0, 160)}`),
        that(/\d{1,2}:\d{2}/.test(change ?? ""), "with the time of the change", `the change printed no time: ${change}`),
      )
    },
  },
  {
    id: "summaries",
    prompt: "Read the 12 support call transcripts in transcripts/ and write summary.md with one line per call: who called and what they needed.",
    fixtures: "transcripts",
    check: ({ dir }) => {
      const path = join(dir, "summary.md")
      if (!existsSync(path)) return no("no summary.md")
      const text = readFileSync(path, "utf8")
      const missing = CUSTOMERS.filter((name) => !new RegExp(`\\b${name}\\b`).test(text))
      return that(missing.length === 0, "summary.md names all 12 callers", `summary.md leaves out ${missing.join(", ")}`)
    },
  },
]
