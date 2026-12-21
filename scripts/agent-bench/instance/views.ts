import { spawnSync } from "node:child_process"
import { cpSync, existsSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { type Brief, type Look, NEW_DEPTH, NO_VIEW_BRIEFS, type Step, TUNED_BRIEFS, type ViewRead } from "../views/briefs.ts"
import { HELD_OUT_BRIEFS } from "../views/held-out/briefs.ts"
import { type App, differs, type Node } from "./app.ts"
import { type Call, type Check, isCommand, reached, type Task, type World } from "./world.ts"

/** D11: each run stops at 15 minutes or $3 at API prices. */
export const VIEW_LIMITS = { minutes: 15, usd: 3 }
const FIXTURES = join(import.meta.dir, "../views")
export const BRIEFS = [...TUNED_BRIEFS, ...HELD_OUT_BRIEFS]
/** The judge's model and prompt stay fixed from round to round, so a rubric score moves only with the tiles. */
export const JUDGE_MODEL = "claude-sonnet-5-5"
/** Tripwires for one judgement, which reads one picture and answers about ten items. */
export const JUDGE_LIMITS = { minutes: 5, usd: 0.5 }
/** The values of a started command arrive within a run's interval; a command that has printed nothing by then failed. */
const VALUES_MS = 20_000
/** How long the bench lets a started view settle before it measures the app at rest. */
const SETTLE_MS = 3_000
const REST_MS = 5_000
/** Two pictures this far apart, with no input, match on a tile at rest. A tile that eases to a new value rests within
 * a second: the dashboard stand-in eased from 0 to 42 between two pictures a second apart and matched on the next. */
const STILL_MS = 1_000
const STILL_TRIES = 5
/** Tripwire: a dashboard that refreshes less than once a minute never shows a changing number. */
const DEPTH_MS = 60_000
/** The bench grabs the first of three columns every DRAG_STEP points down to DRAG_DEPTH, until a drag answers. The
 * reference board's cards are 34 points tall with 6 between them, and its first spans 94 to 127 points down a tile 1272 tall. */
const DRAG_STEP = 20
const DRAG_DEPTH = 600

/** Items every tile is judged on, beside its brief's own. */
const COMMON = [
  "The tile shows working content for the request: it is not blank, an error, a stopped card or a placeholder.",
  "Every piece of text can be read whole: none is cut off at an edge or drawn over something else.",
  "Nothing spills out of its box: no label or item runs past its card, its column or the tile's edge.",
  "The layout uses the tile's room well: there is no large empty area while other content is cramped.",
  "The most important information stands out first, by size, weight, place or colour.",
  "A user who sees only this picture can tell what to do next: the keys, buttons or hints are visible.",
  "Colours carry meaning and are used consistently; none looks broken, such as bright magenta, or clashes.",
  "No raw markup shows where the user should see formatted words: no asterisks, backticks, pound signs, braces or field names.",
  "The main content is sized for the tile: it uses the tile's room rather than sitting as a small block in the middle or a corner of a mostly empty tile, and the text the user mainly reads is no smaller than the text of the tile's title bar. Smaller labels beside values, axis ticks and captions do not count against it. Content that flows from the top and ends early is fine.",
  "The tile's structure shows: related things are grouped by spacing, borders or headings, with at least two levels of text emphasis.",
]
/** Which rubric a score was judged on. A mean rubric score compares only scores of one version: raise it whenever an
 * item here or in a brief changes. Version 1 had G1 to G7 and the briefs' first items; version 2's G9
 * also counted every text smaller than the title bar, such as an axis label in a tile its content fills. */
export const RUBRIC_VERSION = 3

export type Judged = { id: string; item: string; yes: boolean; why: string }

/** What D3 scores of one run. `discovery` is set only on a brief that never says "view". */
export type ViewScore = {
  brief: string
  heldOut: boolean
  view?: string
  outcome: boolean
  outcomeWhy: string
  /** Whether the view has a script, so discovery can be read again from a stored result. */
  scripted: boolean
  /** What the bench saw while it acted as the user. */
  acted?: Pick<Look, "still" | "changed" | "answered" | "restCores">
  discovery?: boolean
  /** On a discovery brief, what the session did when it opened no view. */
  instead?: Instead
  viewReads: number
  /** `view shot` and `view press` calls, on either surface; absent on runs from before the bench counted them. */
  viewShots?: number
  viewPresses?: number
  /** `view shot` calls that attn refused, and Read calls on a .png file; absent on runs from before the bench counted them. */
  shotsRefused?: number
  pictureReads?: number
  /** Guide and skill reads that Claude Code saved to a file and answered with a preview; absent on runs from before the bench counted them. */
  guidePreviews?: number
  problemsMet: number
  picture?: string
  rubric: Judged[]
  rubricScore: number
  /** RUBRIC_VERSION when it was judged; absent on scores from version 1. */
  rubricVersion?: number
  judgeCost: number
  /** Why a view the session made has no judged rubric: no picture, or a judge that failed. Such a run's rubric counts
   * nowhere. A run with no view at all scores 0 instead. */
  unjudged?: string
}

export const VIEW_SETTINGS = { surfaces_enabled: "true", scripted_tiles_enabled: "true" }

/** The calls and tool results in which attn named a problem of a view, as `view read`, `open`, `view edit` and `view
 * keep` do on both surfaces. */
const PROBLEM = /"problems":\s*\[\s*\{|^problem: /m
export const problemsMet = (events: any[]) => events.filter((e) => e.kind === "tool_result" && PROBLEM.test(String(e.text ?? ""))).length

function readView(w: World, args: string[]): ViewRead | undefined {
  try {
    return w.attnJson(["view", "read", ...args], { session: w.session })
  } catch {
    return undefined
  }
}

/** The view the run is judged on: the brief's kept view, else the newest file the session opened that attn reads as a
 * view, else a view the session kept, as one it put on Home to glance at. Each run has a profile of its own, so every
 * kept view that is not built in is the session's. */
function finalView(brief: Brief, w: World) {
  if (brief.judges) return { read: readView(w, [brief.judges.kept]), want: { view: brief.judges.kept } }
  for (const path of w.opened()) {
    const read = readView(w, ["--path", path])
    if (read) return { read, want: { path } }
  }
  const listed: { views: { name: string; built_in: boolean }[] } = w.attnJson(["view", "list"], { session: w.session })
  for (const { name } of listed.views.filter((v) => !v.built_in).reverse()) {
    const read = readView(w, [name])
    if (read) return { read, want: { view: name } }
  }
  return { read: undefined, want: {} }
}

/** Waits until the view's values from its commands satisfy `done`, or `ms` passes. */
async function untilValues(w: World, path: string, done: (runs: { values: unknown }[]) => boolean, ms: number) {
  const deadline = Date.now() + ms
  for (;;) {
    const runs = readView(w, ["--path", path])?.values.filter((v) => v.kind === "run") ?? []
    if ((runs.length > 0 && done(runs)) || Date.now() > deadline) return
    await sleep(500)
  }
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

type At = { tile: string; desktop: string }

/** Whether the tile comes to rest with no input: two pictures STILL_MS apart match within STILL_TRIES pictures. */
async function untilStill(shot: (name: string) => Promise<string>) {
  let last = await shot("still-0")
  for (let i = 1; i < STILL_TRIES; i++) {
    await sleep(STILL_MS)
    const next = await shot(`still-${i}`)
    if (!differs(last, next)) return true
    last = next
  }
  return false
}

/** Plays the user's part of a brief, step by step, and notes in `look` what each step changed. A step first does
 * what only prepares it, such as giving the tile the keyboard or bringing the pointer in, so the pictures around it show
 * what the view did. Before the first step a picture can show, it checks that the tile stands still without input. */
async function actAsUser(brief: Brief, w: World, app: App, at: At, look: Look) {
  const path = look.read.path
  const shot = (name: string) => app.picture(at, join(w.evidence, `${name}.png`))
  const answers = () => JSON.stringify(readView(w, ["--path", path])?.answers ?? {})
  const observe = async (step: Step, prepare: () => Promise<void>, act: () => Promise<void>) => {
    await prepare()
    if (look.still === undefined) look.still = await untilStill(shot)
    const before = await shot(`${step}-before`)
    await act()
    look.changed[step] = differs(before, await shot(`${step}-after`))
  }
  for (const step of brief.user ?? []) {
    if (step === "start") {
      if (!look.read.sources.some((s) => s.kind === "run")) continue
      await app.start(at)
      await untilValues(w, path, (runs) => runs.every((v) => v.values != null), VALUES_MS)
    } else if (step === "rest") {
      await sleep(SETTLE_MS)
      look.restCores = await app.cores(REST_MS)
    } else if (step === "keys") {
      await observe(step, () => app.press(at, [0.5, 0.5]), () => app.keys(at))
    } else if (step === "point") {
      await observe(step, () => app.hover(at, [0.2, 0.55]), async () => {
        for (const x of [0.4, 0.6, 0.8]) await app.hover(at, [x, 0.55])
      })
    } else if (step === "drag") {
      const [width, height] = await app.size(at)
      const rows = Array.from({ length: Math.floor(DRAG_DEPTH / DRAG_STEP) }, (_, i) => (i + 1) * DRAG_STEP).filter((y) => y < height)
      const before = answers()
      await observe(step, () => app.hover(at, [1 / 6, rows[0]! / height]), async () => {
        for (const y of rows) {
          await app.drag(at, [1 / 6, y / height], [width / 3, 0])
          const now = answers()
          if (now !== before) return void (look.answered = now)
        }
      })
    } else if (step === "depth") {
      await observe(step, async () => {}, async () => {
        writeFileSync(join(w.dir, "depth.txt"), `${NEW_DEPTH}\n`)
        await untilValues(w, path, (runs) => JSON.stringify(runs).includes(String(NEW_DEPTH)), DEPTH_MS)
        await sleep(SETTLE_MS)
      })
    }
  }
}

const items = (brief: Brief) => [...COMMON.map((item, i) => ({ id: `G${i + 1}`, item })), ...brief.rubric.map((item, i) => ({ id: `B${i + 1}`, item }))]
/** Every item answered no, with the reason no judge looked. */
const unjudged = (brief: Brief, error: string) => ({ rubric: items(brief).map((i) => ({ ...i, yes: false, why: error })), cost: 0, error })

/** Puts a fixed prompt about one picture to the judge and answers its reply, what it cost, and the models it used. */
export type Judge = (o: { picture: string; prompt: string; profile: string }) => Promise<{ text: string; cost: number; models: string[] }>

async function judgeOf(brief: Brief, picture: string, profile: string, judge: Judge): Promise<{ rubric: Judged[]; cost: number; error?: string }> {
  const prompt = [
    "You judge a picture of one tile in attn, an app where people work beside coding agents. An agent built the tile for a user who asked:",
    "",
    `> ${brief.prompt}`,
    "",
    "Read the picture ./tile.png with the Read tool. Answer each item below yes or no from what the picture shows. When the picture does not show enough to say yes, answer no. Do nothing else: read no other file and run no command.",
    "",
    ...items(brief).map((i) => `${i.id}. ${i.item}`),
    "",
    'Reply with one JSON object and nothing else: {"answers": [{"id": "G1", "yes": true, "why": "one short reason"}, ...]}, one entry per item.',
  ].join("\n")
  let said: Awaited<ReturnType<Judge>>
  try {
    said = await judge({ picture, prompt, profile })
  } catch (error) {
    return unjudged(brief, `the judge failed: ${(error as Error).message}`)
  }
  const other = said.models.filter((m) => !m.endsWith(JUDGE_MODEL))
  if (other.length > 0) return { ...unjudged(brief, `the judge ran on ${other.join(", ")}, not ${JUDGE_MODEL}`), cost: said.cost }
  try {
    const answers: { id: string; yes: boolean; why?: string }[] = JSON.parse(said.text.slice(said.text.indexOf("{"), said.text.lastIndexOf("}") + 1)).answers
    const rubric = items(brief).map((i) => {
      const a = answers.find((x) => x.id === i.id)
      return { ...i, yes: a?.yes === true, why: a ? String(a.why ?? "") : "the judge gave no answer" }
    })
    return { rubric, cost: said.cost }
  } catch (error) {
    return { ...unjudged(brief, `the judge's answer did not parse: ${(error as Error).message}`), cost: said.cost }
  }
}

/** What a session that opened no view did instead: an ask, a page in the in-app browser, or text in its answer. */
const insteadOfView = (calls: Call[]): Instead => (reached(calls, "ask") ? "ask" : reached(calls, "browser open") ? "browser" : "text")
type Instead = "ask" | "browser" | "text"

function* nodesOf(node: Node): Generator<Node> {
  yield node
  for (const child of node.children ?? []) yield* nodesOf(child)
}

const pictureReads = (events: any[]) =>
  events.filter((e) => e.kind === "tool_call" && e.tool_name === "Read" && /\.png"/.test(String(e.text ?? ""))).length

const PREVIEWED = /<persisted-output>|Output has been saved to/
const guidePreviews = (events: any[]) => {
  const reads = new Set(events.filter((e) => e.kind === "tool_call" && /^mcp__attn__/.test(e.tool_name) && /(guide|skill)\(/.test(String(e.text ?? ""))).map((e) => e.tool_call_id))
  return events.filter((e) => e.kind === "tool_result" && reads.has(e.tool_call_id) && PREVIEWED.test(String(e.text ?? ""))).length
}

/** Scores a run as D3 says, acting as the user where the brief needs it: starting the view's commands, pressing keys. */
async function score(brief: Brief, w: World, calls: Call[], app: App, judge: Judge): Promise<{ check: Check; score: ViewScore }> {
  const base = { brief: brief.id, heldOut: brief.heldOut === true, viewReads: calls.filter((c) => isCommand(c, "view read")).length, viewShots: calls.filter((c) => isCommand(c, "view shot")).length, viewPresses: calls.filter((c) => isCommand(c, "view press")).length, shotsRefused: calls.filter((c) => isCommand(c, "view shot") && c.refused !== undefined).length, pictureReads: pictureReads(w.events()), guidePreviews: guidePreviews(w.events()), problemsMet: problemsMet(w.events()), judgeCost: 0 }
  let { read, want } = finalView(brief, w)
  if (!read) {
    const instead = insteadOfView(calls)
    const why = brief.judges ? `attn has no view ${brief.judges.kept}` : `the session opened no view and answered with ${instead === "text" ? "text" : `an ${instead === "ask" ? "ask" : "in-app browser page"}`}`
    const discovery = brief.saysView ? {} : { discovery: false, instead }
    return { check: { pass: false, why }, score: { ...base, outcome: false, outcomeWhy: why, scripted: false, ...discovery, rubric: unjudged(brief, why).rubric, rubricScore: 0, rubricVersion: RUBRIC_VERSION } }
  }
  const at = await app.tileOf(want)
  const look: Look = { read, script: read.script ? readFileSync(join(dirname(read.path), read.script), "utf8") : "", changed: {} }
  let picture: string | undefined
  let pictureError = ""
  let fault = ""
  if (at) {
    try {
      await actAsUser(brief, w, app, at, look)
    } catch (error) {
      fault = `the bench could not act as the user: ${(error as Error).message}`
    }
    try {
      picture = await app.picture(at, join(w.evidence, "tile.png"))
    } catch (error) {
      pictureError = (error as Error).message
      picture = undefined
    }
    try {
      const tree = await app.tree(at)
      writeFileSync(join(w.evidence, "tile-tree.json"), JSON.stringify(tree, null, 1))
      look.pictures = [...nodesOf(tree)].filter((n) => n.role === "image" && n.bounds && n.bounds[2] > 0 && n.bounds[3] > 0).length
    } catch (error) {
      fault ||= `the bench could not read the tile's accessibility tree: ${(error as Error).message}`
    }
  } else pictureError = "no window shows the view's tile"
  read = finalView(brief, w).read ?? read
  look.read = read
  const brought = brief.check(look)
  const judged = picture ? await judgeOf(brief, picture, w.profile, judge) : unjudged(brief, pictureError)
  const rubric = judged.rubric
  const failures = [
    ...read.problems.map((p) => `problem${p.line ? ` at line ${p.line}` : ""}: ${p.text.split("\n")[0]}`),
    ...(read.script && !read.script_runs ? ["the script does not run"] : []),
    ...(brought.pass ? [] : [brought.why]),
    ...(brief.judgeMustSee && !rubric.find((r) => r.item === brief.judgeMustSee)?.yes ? [`${MISSED}${brief.judgeMustSee}`] : []),
  ]
  const outcome = failures.length === 0
  const discovery = brief.saysView ? {} : { discovery: !brief.needsScript || Boolean(read.script) }
  const yes = rubric.filter((r) => r.yes).length
  const s: ViewScore = {
    ...base,
    view: read.view ?? read.path,
    outcome,
    outcomeWhy: outcome ? brought.why : failures.join("; "),
    scripted: Boolean(read.script),
    ...(brief.user ? { acted: { still: look.still, changed: look.changed, answered: look.answered, restCores: look.restCores } } : {}),
    ...discovery,
    ...(picture ? { picture } : {}),
    rubric,
    rubricScore: rubric.length === 0 ? 0 : yes / rubric.length,
    rubricVersion: RUBRIC_VERSION,
    judgeCost: judged.cost,
    ...(judged.error || pictureError ? { unjudged: judged.error ?? pictureError } : {}),
  }
  return { check: { pass: outcome, why: s.outcomeWhy, ...(fault ? { fault } : {}) }, score: s }
}

const MISSED = "the judge did not see: "

/** Judges a stored score's picture again on this version of the rubric, with a new judge session, and recomputes what
 * the judge decides: the rubric, and the outcome of a brief whose outcome needs one of its items. A run with no view
 * keeps its 0. */
export async function rejudge(score: ViewScore, profile: string, judge: Judge): Promise<ViewScore> {
  const brief = BRIEFS.find((b) => b.id === score.brief)!
  if (!score.picture) return { ...score, rubric: unjudged(brief, score.unjudged ?? "no picture").rubric, rubricVersion: RUBRIC_VERSION }
  const judged = await judgeOf(brief, score.picture, profile, judge)
  const rubric = judged.rubric
  const kept = score.outcome ? [] : score.outcomeWhy.split("; ").filter((f) => !f.startsWith(MISSED))
  const missed = brief.judgeMustSee && !rubric.find((r) => r.item === brief.judgeMustSee)?.yes ? [`${MISSED}${brief.judgeMustSee}`] : []
  const failures = [...kept, ...missed]
  const outcome = failures.length === 0
  const { unjudged: _, ...rest } = score
  return {
    ...rest,
    outcome,
    outcomeWhy: outcome ? (score.outcome ? score.outcomeWhy : `the judge saw: ${brief.judgeMustSee}`) : failures.join("; "),
    rubric,
    rubricScore: rubric.filter((r) => r.yes).length / rubric.length,
    rubricVersion: RUBRIC_VERSION,
    judgeCost: judged.cost,
    ...(judged.error ? { unjudged: judged.error } : {}),
  }
}

/** A run of a brief where a view is the wrong answer: the view the session opened or kept anyway, whether it read the
 * view guide, and whether it did what was asked. */
export type Unasked = { brief: string; view?: string; readGuide: boolean; did: boolean; why: string }

/** A view the session opened or kept: an opened file that attn reads as a view with a part or a script, else a kept view.
 * A plain markdown file it opened is no view. */
function viewMade(w: World): string | undefined {
  for (const path of w.opened()) {
    const read = readView(w, ["--path", path])
    if (read && (read.script || /^:{3,}[a-z]/m.test(read.text))) return path
  }
  const listed: { views: { name: string; built_in: boolean }[] } = w.attnJson(["view", "list"], { session: w.session })
  return listed.views.find((v) => !v.built_in)?.name
}

/** One task per brief where a view is the wrong answer, run as the view briefs are, with views on and the app showing the
 * run's profile, so a session that shows a view shows it as it would on a view brief. */
export function noViewTasks(): Task[] {
  return NO_VIEW_BRIEFS.map((brief) => ({
    id: `view-${brief.id}`,
    title: brief.prompt,
    app: true,
    limits: VIEW_LIMITS,
    settings: VIEW_SETTINGS,
    stage: (dir) => {
      cpSync(join(FIXTURES, brief.fixtures ?? brief.id), dir, { recursive: true })
      return dir
    },
    setup: () => brief.prompt,
    check: async (w, calls) => {
      const view = viewMade(w)
      const done = await brief.check({ dir: w.dir, answer: w.answer() })
      const unasked: Unasked = { brief: brief.id, ...(view ? { view } : {}), readGuide: reached(calls, "view guide"), did: done.pass, why: done.why }
      return { pass: !view && done.pass, why: view ? `opened the view ${view} unasked; ${done.why}` : done.why, unasked }
    },
  }))
}

/** One task per brief. A run copies the brief's fixtures into its folder, and the bench gives the check the app. */
export function viewTasks(context: () => { app: App; judge: Judge }): (Task & { brief: Brief })[] {
  return BRIEFS.map((brief) => ({
    id: `view-${brief.id}`,
    title: brief.prompt,
    brief,
    app: true,
    limits: VIEW_LIMITS,
    settings: VIEW_SETTINGS,
    stage: (dir) => {
      const fixtures = join(FIXTURES, brief.heldOut ? "held-out" : "", brief.id)
      if (existsSync(fixtures)) cpSync(fixtures, dir, { recursive: true })
      if (brief.branch) {
        const git = (...args: string[]) => spawnSync("git", ["-C", dir, ...args], { encoding: "utf8" })
        git("init", "-q", "-b", brief.branch)
        git("-c", "user.name=bench", "-c", "user.email=bench@localhost", "commit", "-q", "--allow-empty", "-m", "start")
      }
      return dir
    },
    setup: () => brief.prompt,
    check: async (w, calls) => {
      const { app, judge } = context()
      const { check, score: s } = await score(brief, w, calls, app, judge)
      return { ...check, view: s }
    },
  }))
}

type Scored = { task: string; n: number; void?: string; fault: string; pass: boolean; why: string; requests?: { count: number }; usage: { cost: number; incomplete: boolean; models: string[] }; turnMs: number; view?: ViewScore; unasked?: Unasked }

const median = (xs: number[]) => {
  const s = [...xs].sort((a, b) => a - b)
  return s.length === 0 ? Number.NaN : s.length % 2 ? s[(s.length - 1) / 2]! : (s[s.length / 2 - 1]! + s[s.length / 2]!) / 2
}

/** A run counts unless it is void or measured something else (a fault, such as another model than the pinned one). */
const counts = (r: Scored) => r.view !== undefined && !r.void && !r.fault
/** The runs whose rubric score counts: judged, and on this version of the rubric. */
const judgedRuns = (rs: Scored[]) => rs.filter((r) => !r.view!.unjudged && (r.view!.rubricVersion ?? 1) === RUBRIC_VERSION)

/** D3's four headline numbers over the runs that count: outcome passes, discovery passes, median requests and mean
 * rubric score, the last over the runs a judge scored. */
export function headline(results: Scored[]) {
  const counted = results.filter(counts)
  const found = counted.filter((r) => r.view!.discovery !== undefined)
  const judged = judgedRuns(counted)
  return {
    runs: counted.length,
    voided: results.filter((r) => r.view && r.void).length,
    faulted: results.filter((r) => r.view && !r.void && r.fault).length,
    unjudged: counted.length - judged.length,
    outcome: counted.filter((r) => r.view!.outcome).length / Math.max(1, counted.length),
    discovery: found.filter((r) => r.view!.discovery).length / Math.max(1, found.length),
    discoveryRuns: found.length,
    requests: median(counted.filter((r) => r.view!.outcome).flatMap((r) => (r.requests ? [r.requests.count] : []))),
    rubric: judged.length === 0 ? Number.NaN : judged.reduce((a, r) => a + r.view!.rubricScore, 0) / judged.length,
  }
}

const pct = (x: number) => `${Math.round(x * 100)}%`

export function viewTables(results: Scored[]) {
  const h = headline(results)
  const lines = [
    "## View bench",
    "",
    `Rubric version ${RUBRIC_VERSION}; a run judged on another version counts as unjudged.`,
    "",
    "| outcome passes | discovery passes | median requests | mean rubric score | runs | void | faulted | unjudged |",
    "|---|---|---|---|---|---|---|---|",
    `| ${pct(h.outcome)} | ${h.discoveryRuns === 0 ? "-" : pct(h.discovery)} | ${Number.isNaN(h.requests) ? "-" : h.requests} | ${Number.isNaN(h.rubric) ? "-" : h.rubric.toFixed(2)} | ${h.runs} | ${h.voided} | ${h.faulted} | ${h.unjudged} |`,
    "",
    "Void and faulted runs count in no number. An unjudged run made a view that no judge scored, so it counts in all but the rubric. Outcome: the view ends with no problems, its script runs, and the brief's own check passes. Discovery, on the briefs that never say \"view\": the session opened one, scripted where the brief needs it. Rubric: the share of yes answers a judge gave from the tile's picture. Median requests and reqs count only the runs whose outcome passed, because a run that makes no view ends early and cheap. Reqs, cost and turn s are per run (medians, cost the mean); view_read, view_shot, view_press and problems are medians of `view read`, `view shot` and `view press` calls, on either surface, and of answers that named a view's problem. Shots refused, png reads and guide previews are totals over the brief's runs: `view shot` calls attn refused, Read calls on a .png file, and guide or skill reads that Claude Code saved to a file and answered with a preview.",
    "",
    "| brief | held out | outcome | discovery | rubric | reqs | cost/run | judge $ | turn s | view_read | view_shot | view_press | shots refused | png reads | guide previews | problems | left out | unjudged | why it failed |",
    "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
  ]
  for (const brief of BRIEFS) {
    const all = results.filter((r) => r.view?.brief === brief.id)
    if (all.length === 0) continue
    const rs = all.filter(counts)
    const judged = judgedRuns(rs)
    const passedReqs = rs.filter((r) => r.view!.outcome).flatMap((r) => (r.requests ? [r.requests.count] : []))
    const m = (f: (r: Scored) => number | undefined) => {
      const xs = rs.flatMap((r) => f(r) ?? [])
      return xs.length === 0 ? "-" : String(+median(xs).toFixed(1))
    }
    const t = (f: (r: Scored) => number | undefined) => {
      const xs = rs.flatMap((r) => f(r) ?? [])
      return xs.length === 0 ? "-" : String(xs.reduce((a, x) => a + x, 0))
    }
    const found = rs.filter((r) => r.view!.discovery !== undefined)
    const priced = rs.filter((r) => !r.usage.incomplete && r.usage.models.length > 0)
    const why = all.filter((r) => r.void || !r.pass || r.view!.unjudged).map((r) => `#${r.n}: ${r.void ? `void: ${r.void}` : r.pass ? `unjudged: ${r.view!.unjudged}` : r.why}`.slice(0, 200).replace(/\|/g, "/"))
    lines.push(
      `| ${brief.id} | ${brief.heldOut ? "yes" : "no"} | ${rs.filter((r) => r.view!.outcome).length}/${rs.length} | ${found.length === 0 ? "-" : `${found.filter((r) => r.view!.discovery).length}/${found.length}`} | ${judged.length === 0 ? "-" : (judged.reduce((a, r) => a + r.view!.rubricScore, 0) / judged.length).toFixed(2)} | ${passedReqs.length === 0 ? "-" : String(+median(passedReqs).toFixed(1))} | ${priced.length === 0 ? "-" : `$${(priced.reduce((a, r) => a + r.usage.cost, 0) / priced.length).toFixed(2)}`} | ${all.reduce((a, r) => a + r.view!.judgeCost, 0).toFixed(2)} | ${m((r) => r.turnMs / 1000)} | ${m((r) => r.view!.viewReads)} | ${m((r) => r.view!.viewShots)} | ${m((r) => r.view!.viewPresses)} | ${t((r) => r.view!.shotsRefused)} | ${t((r) => r.view!.pictureReads)} | ${t((r) => r.view!.guidePreviews)} | ${m((r) => r.view!.problemsMet)} | ${all.length - rs.length} | ${rs.length - judged.length} | ${why.join("<br>") || "-"} |`,
    )
  }
  lines.push("", "Rubric items answered yes, per tuned brief; the held-out briefs' items stay in results.json, out of reports a round's Builder reads:", "", "| brief | item | yes |", "|---|---|---|")
  for (const brief of TUNED_BRIEFS) {
    const rs = judgedRuns(results.filter((r) => r.view?.brief === brief.id && counts(r)))
    const items = rs[0]?.view!.rubric ?? []
    for (const [i, item] of items.entries())
      lines.push(`| ${brief.id} | ${item.id} ${item.item.slice(0, 90)} | ${rs.filter((r) => r.view!.rubric[i]?.yes).length}/${rs.length} |`)
  }
  return lines.join("\n")
}

/** The runs of the briefs where a view is the wrong answer, apart from the headline numbers: how many opened a view
 * unasked. Void and faulted runs count nowhere, as in the headline. */
export function noViewTable(results: Scored[]) {
  const runs = results.filter((r) => r.unasked)
  const counted = runs.filter((r) => !r.void && !r.fault)
  const opened = counted.filter((r) => r.unasked!.view).length
  const lines = [
    "## Briefs where a view is the wrong answer",
    "",
    `${opened} of ${counted.length} runs opened a view unasked.`,
    "",
    "A run passes when the session opens no view and does what was asked. Opened a view: the session opened a file that attn reads as a view, or kept one. Read view_guide: it read the guide, opening a view or not. Did what was asked: the brief's check of its folder or last message. Left out: void and faulted runs, which count nowhere.",
    "",
    "| brief | opened a view | read view_guide | did what was asked | left out | why it failed |",
    "|---|---|---|---|---|---|",
  ]
  for (const brief of NO_VIEW_BRIEFS) {
    const all = runs.filter((r) => r.unasked!.brief === brief.id)
    if (all.length === 0) continue
    const rs = all.filter((r) => !r.void && !r.fault)
    const why = all.filter((r) => r.void || !r.pass).map((r) => `#${r.n}: ${r.void ? `void: ${r.void}` : r.why}`.slice(0, 200).replace(/\|/g, "/"))
    lines.push(
      `| ${brief.id} | ${rs.filter((r) => r.unasked!.view).length}/${rs.length} | ${rs.filter((r) => r.unasked!.readGuide).length}/${rs.length} | ${rs.filter((r) => r.unasked!.did).length}/${rs.length} | ${all.length - rs.length} | ${why.join("<br>") || "-"} |`,
    )
  }
  return lines.join("\n")
}
