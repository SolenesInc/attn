import { Database } from "bun:sqlite"
import { spawn, spawnSync } from "node:child_process"
import { appendFileSync, constants, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from "node:fs"
import { homedir, tmpdir } from "node:os"
import { dirname, join, resolve } from "node:path"
import { App } from "./app.ts"
import { ASK_TASKS, OUTPOST_ASK_TASKS } from "./asks.ts"
import { GRID_PROBES, PROBES } from "./probes.ts"
import { HARDER_TASKS, SCRIPT_TASKS, UNGROUPED_TASKS, TASKS } from "./tasks.ts"
import { BRIEFS, JUDGE_LIMITS, noViewTable, noViewTasks, rejudge, RUBRIC_VERSION, JUDGE_MODEL, type Judge, type Unasked, viewTables, viewTasks, type ViewScore } from "./views.ts"
import { attnCalls, blockedRuns, type Call, type Check, claudeLatch, claudeNotSent, claudeRequests, claudeThinking, cliRuns, codexRequests, codexRuns, isCommand, metrics, type Metrics, type Records, type Requests, retryWaitMs, run, shellRuns, takesProfile, type Task, toolOutcomes, unrecorded, type World } from "./world.ts"

const repository = resolve(import.meta.dir, "../../..")
/** Tripwires. The prototype's runs took 13 to 38 s and C16's under a minute; a run that reaches these is stuck. */
const LAUNCH_DEADLINE_MS = 3 * 60_000
const RUN_DEADLINE_MS = 10 * 60_000
/** Tripwire for a delegation that attn accepted: its agent starts as any session does. */
const DELEGATE_DEADLINE_MS = LAUNCH_DEADLINE_MS
/** Tripwire. Adding an outpost builds attn for it first, which took 4m25s on a cold cache. */
const OUTPOST_ADD_MS = 15 * 60_000
const POLL_MS = 500

const arg = (name: string) => {
  const i = process.argv.indexOf(`--${name}`)
  return i >= 0 ? process.argv[i + 1] : undefined
}
const flag = (name: string) => process.argv.includes(`--${name}`)
const list = (value: string | undefined, fallback: string) => (value ?? fallback).split(",").filter(Boolean)

const grid = flag("grid")
/** The checkout whose attn the bench measures: its attn, attnd, app, PTY host and wsctl, built there beforehand with
 * `make build build-pty-host`. The bench's own code, briefs and fixtures stay this checkout's, so one bench compares
 * two products. */
const product = resolve(arg("product") ?? repository)
const builtAttn = resolve(arg("attn") ?? join(product, "attn"))
if (!existsSync(builtAttn)) throw new Error(`${builtAttn} does not exist: run make build, or pass --attn <binary>`)
const withoutAttnEnv = () => Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^(ATTN_|CLAUDE|CODEX_|SIGMA_)/.test(key)))

function newInstance(requested: string | undefined) {
  const usage = "pass --instance <name>: a new instance this run creates, changes and cleans"
  if (!requested) throw new Error(usage)
  const attn = (args: string[]) => spawnSync(builtAttn, args, { env: withoutAttnEnv(), encoding: "utf8" })
  const resolved = attn(["instance", "resolve", "--instance", requested])
  if (resolved.status !== 0) throw new Error(`${usage}: ${resolved.stderr.trim()}`)
  const name: string = JSON.parse(resolved.stdout).instance
  if (name === "" || name === "dev") throw new Error(`${usage}: --instance ${requested} is attn's ${name || "default"} instance`)
  const listed = attn(["instance", "list", "--json"])
  if (listed.status !== 0) throw new Error(`attn instance list --json exited ${listed.status}: ${listed.stderr.trim()}`)
  if (JSON.parse(listed.stdout).instances.some((i: { instance: string }) => i.instance === name))
    throw new Error(`${usage}: instance ${name} already exists, so the bench leaves it alone. Pick a new name, or clean it with: attn instance clean ${name}`)
  return name
}
const instance = newInstance(arg("instance"))
const toolHome = arg("tool-home") && resolve(arg("tool-home")!)
/** The tool home on each outpost, as ssh resolves it there: an absolute path, because the outpost's own HOME may differ. */
const outpostToolHome = arg("outpost-tool-home")
if (outpostToolHome && !/^\/[\w./-]+$/.test(outpostToolHome)) throw new Error(`--outpost-tool-home takes an absolute path on the outpost, got ${outpostToolHome}`)
const parallel = Number(arg("parallel") ?? 2)
const keep = flag("keep")
/** D12 of the view plot: a pass measures attn with Claude Code's claude.ai connectors off, and a side cell turns them on. */
const connectors = arg("connectors") ?? "off"
if (connectors !== "on" && connectors !== "off") throw new Error(`--connectors takes on or off, not ${connectors}`)
/** A mock agent fixture played in place of Claude Code, for proving the bench's scorer without a model. */
const standIn = arg("stand-in") && resolve(arg("stand-in")!)
const MOCK_AGENT = join(repository, "app/scripts/real-app-harness/mockAgent.mjs")

let app: App | undefined
const VIEW_TASKS = viewTasks(() => ({ app: app!, judge: askJudge }))
const NO_VIEW_TASKS = noViewTasks()
const ALL = [...TASKS, ...HARDER_TASKS, ...UNGROUPED_TASKS, ...SCRIPT_TASKS, ...ASK_TASKS, ...OUTPOST_ASK_TASKS, ...PROBES, ...VIEW_TASKS, ...NO_VIEW_TASKS]
const byId = (ids: string[]) => ids.map((id) => ALL.find((t) => t.id === id)!)
/** The thirteen tasks of c6-final.md on the plot s-ct56cj, which the four tools are proven on. */
const C6_FINAL = byId(["progress", "ask", "msg-delegate", "coding", "seed-lifecycle", "plot-order", "open-ask-refusal", "coding-tests", "read-agent", "close-self", "add-crew", "chief-journal", "present-change"])
const groups: Record<string, Task[]> = {
  probes: PROBES,
  asks: ASK_TASKS,
  harder: HARDER_TASKS,
  scripts: SCRIPT_TASKS,
  "c6-final": C6_FINAL,
  grid: [...TASKS, ...HARDER_TASKS, ...ASK_TASKS, ...GRID_PROBES],
  views: [...VIEW_TASKS, ...NO_VIEW_TASKS],
  "views-tuned": [...VIEW_TASKS.filter((t) => !t.brief.heldOut), ...NO_VIEW_TASKS],
  "views-no-view": NO_VIEW_TASKS,
  "views-held-out": VIEW_TASKS.filter((t) => t.brief.heldOut),
  "views-unnamed": VIEW_TASKS.filter((t) => !t.brief.saysView && !t.brief.heldOut),
}
/** Finished passes whose stored pictures are judged again on this version of the rubric, instead of running tasks. */
const rejudging = list(arg("rejudge"), "").map((folder) => resolve(folder))
const taskIds = rejudging.length > 0 ? [] : list(arg("tasks") ?? (grid ? "grid" : undefined), TASKS.map((t) => t.id).join(",")).flatMap((id) => groups[id]?.map((t) => t.id) ?? [id])
/** Runs per cell of a task: in the grid, three of each task and one of each probe; three of each view brief (D7). */
const runsOf = (task: Task) => Number(arg("runs") ?? ((grid && !PROBES.includes(task)) || task.app ? 3 : 1))
const tasks = taskIds.map((id) => ALL.find((t) => t.id === id) ?? (() => { throw new Error(`no task ${id}; tasks: ${ALL.map((t) => t.id).join(", ")}`) })())

/** A harness as a cell names it: the agent attn launches, whether Claude Code's code mode is on, and the model. */
type Harness = { name: string; agent: "claude" | "codex" | "sigma"; codeMode: boolean; model: string; effort: string }
const harnesses: Harness[] = list(arg("harness"), "claude,codex").map((spec) => {
  const [name, pin = ""] = spec.split("@") as [string, string?]
  const [model = "", effort = ""] = pin.split(":")
  const agent = name === "claude-code-mode" ? "claude" : name
  if (agent !== "claude" && agent !== "codex" && agent !== "sigma") throw new Error(`no harness ${name}: claude, claude-code-mode, codex or sigma, each with an optional @model or @model:effort`)
  return { name: spec, agent, codeMode: name === "claude-code-mode", model, effort }
})
const outposts = list(arg("outpost"), "").map((spec) => {
  const [name, ssh] = spec.split("=")
  if (!name || !ssh) throw new Error(`--outpost takes <outpost name>=<ssh destination>, got ${spec}`)
  return { name, ssh }
})

type Place = { name: string; ssh?: string }
type Cell = { harness: Harness; place: Place; id: string }
const cells: Cell[] = []
const places: Place[] = flag("no-home") ? outposts : [{ name: "home" }, ...outposts]
if (places.length === 0) throw new Error("--no-home runs the cells on the outposts only: pass --outpost")
for (const place of places)
  for (const harness of harnesses) {
    if (place.name !== "home" && (harness.codeMode || harnesses.find((h) => h.agent === harness.agent && !h.codeMode) !== harness)) continue
    cells.push({ harness, place, id: `${harness.name} ${place.name}`.replace(/[^\w.@ -]/g, "_") })
  }
const homeOnly = tasks.filter((t) => t.stage && !t.stagesOnOutposts)
if (cells.some((c) => c.place.ssh) && homeOnly.length > 0) throw new Error(`${homeOnly.map((t) => t.id).join(", ")} stage a folder on this machine, so they run on the home only`)
for (const t of tasks)
  if (t.outpost && !outposts.some((o) => o.name === t.outpost)) throw new Error(`${t.id} names the outpost ${t.outpost} to the agent: pass --outpost ${t.outpost}=<ssh destination>`)
const runsAt = (task: Task, cell: Cell) => !(task.outpost && cell.place.ssh)
const codexDelegates = (onOutpost: boolean) => tasks.some((t) => t.id === "msg-delegate") && cells.some((c) => c.harness.agent === "codex" && Boolean(c.place.ssh) === onOutpost)
if ((!toolHome && codexDelegates(false)) || (!outpostToolHome && codexDelegates(true)))
  throw new Error("msg-delegate saves its delegate's folder as trusted in the Codex home, so with codex it runs only with --tool-home <dir>, and on an outpost with --outpost-tool-home <dir>, never on your own ~/.codex")
cells.sort((a, b) => Number(a.harness.codeMode) - Number(b.harness.codeMode))

const stamp = new Date().toISOString().replace(/[:.]/g, "-")
const out = join(import.meta.dir, "runs", stamp)
const resolved: { dataDir: string; appName: string; appLocalDataDir: string } = JSON.parse(run(builtAttn, ["instance", "resolve", "--instance", instance], withoutAttnEnv()).stdout)
const dataDir = resolved.dataDir
const workRoot = mkdtempSync(join(realpathSync(tmpdir()), "attn-agent-bench-"))
mkdirSync(out, { recursive: true })

/** The instance runs from a folder where `attn` is a recorder: it notes each command an agent runs, with its arguments
 * and exit code, and runs the real CLI beside it. A harness's own hook calls pass through unrecorded. It writes to a pipe because Codex's
 * read-only sandbox refuses a file, in lines short enough for the pipe to keep whole. A command's id is random, because a
 * sandbox gives each command the same few process ids. It reads what the command says on stderr, where attn names a sandbox
 * that keeps it from its socket. */
const bash = spawnSync("bash", ["-c", "command -v bash"], { encoding: "utf8" }).stdout.trim()
const cliLog = join(workRoot, "attn-cli.log")
const recorder = join(workRoot, "attn-cli.pipe")
const binaries = join(workRoot, "bin")
const attnBinary = join(binaries, "attn-cli")
mkdirSync(binaries)
/** `make build-app` rebuilds `attn` and `attnd` too, so it runs before they are copied: an app beside an older daemon
 * never answers. */
const needsApp = tasks.some((t) => t.app)
if (needsApp) App.build({ repository: product, instance, binaries, env: withoutAttnEnv(), appName: resolved.appName, log: join(out, "app.log") })
copyFileSync(builtAttn, attnBinary, constants.COPYFILE_FICLONE)
copyFileSync(join(dirname(builtAttn), "attnd"), join(binaries, "attnd"), constants.COPYFILE_FICLONE)
/** The daemon runs every terminal in the shared PTY host it finds beside itself. */
const ptyHost = join(product, "pty-host/target/release/attn-pty-host")
if (!existsSync(ptyHost)) throw new Error(`${ptyHost} does not exist: run make build-pty-host`)
copyFileSync(ptyHost, join(binaries, "attn-pty-host"), constants.COPYFILE_FICLONE)
writeFileSync(cliLog, "")
if (spawnSync("mkfifo", [recorder]).status !== 0) throw new Error(`mkfifo ${recorder} failed`)
const recording = spawn("bash", ["-c", `exec cat <>'${recorder}' >>'${cliLog}'`], { stdio: "ignore" })
recording.unref()
process.on("exit", () => recording.kill())
writeFileSync(
  join(binaries, "attn"),
  `#!${bash}
case "$1" in _*) exec '${attnBinary}' "$@" ;; esac
id=\${SRANDOM:?}.$SRANDOM
argv=$([ $# -eq 0 ] || printf '%s\\0' "$@" | base64 | tr -d '\\n')
note() { { printf '%s\\n' "$*" 1<>'${recorder}'; } 2>/dev/null; }
for ((i = 0; i < \${#argv}; i += 3000)); do note arg "$id" "\${argv:i:3000}"; done
note start "$id" "$EPOCHREALTIME" "\${ATTN_TERMINAL_ID:--}" "\${CODEX_THREAD_ID:-\${SIGMA_ROOT_CONVERSATION:--}}"
exec 3>&1 4>&2
blocked=$(
  '${attnBinary}' "$@" 2>&1 >&3 3>&- 4>&- | while IFS= read -r line || [ -n "$line" ]; do
    printf '%s\\n' "$line" >&4
    [[ $line == *"the sandbox blocks attn's socket"* ]] && printf blocked
  done
  exit "\${PIPESTATUS[0]}"
)
code=$?
[ "$code" = 0 ] && blocked=
note end "$id" "$code" "\${blocked:+blocked}"
exit $code
`,
  { mode: 0o755 },
)

/** The recorder must be proven before a run depends on it: it needs a bash 5.1 for its clock and random ids, and the pipe must reach the log. */
const recorded = () => {
  spawnSync(join(binaries, "attn"), ["version"], { env: withoutAttnEnv(), stdio: "ignore" })
  return cliRuns(readFileSync(cliLog, "utf8")).some((r) => r.at > 0 && r.code === 0)
}
for (let waited = 0; !recorded(); waited += 50) {
  if (waited > 5_000) throw new Error(`the recorder at ${join(binaries, "attn")} logs no attn command with ${bash}: it needs bash 5.1 or newer on PATH, and a system with mkfifo`)
  await new Promise((r) => setTimeout(r, 50))
}

const baseEnv = (): NodeJS.ProcessEnv => {
  return {
    ...withoutAttnEnv(),
    ATTN_INSTANCE: instance,
    ATTN_HEADLESS_TASKS: "off",
    ...(toolHome ? { ATTN_TOOL_HOME: toolHome, CLAUDE_CONFIG_DIR: join(toolHome, ".claude"), CODEX_HOME: join(toolHome, ".codex"), SIGMA_HOME: join(toolHome, ".sigma") } : {}),
  }
}
let daemonEnv = baseEnv()

function attnRaw(args: string[], opts: { stdin?: string; cwd?: string; env?: NodeJS.ProcessEnv } = {}) {
  const r = run(attnBinary, args, opts.env ?? daemonEnv, { stdin: opts.stdin, cwd: opts.cwd ?? repository })
  if (r.status !== 0) throw new Error(`attn ${args.join(" ")} exited ${r.status}: ${(r.stdout + r.stderr).trim().slice(0, 600)}`)
  return r.stdout
}
const json = (text: string) => JSON.parse(text.slice(text.search(/[[{]/)))

function column(path: string, sql: string, ...values: (string | number)[]): string[] {
  const db = new Database(path, { readonly: true })
  try {
    return db.query(sql).values(...values).map((row) => String(row[0]))
  } finally {
    db.close()
  }
}

/** The harness's own id for the conversation a session holds, which its shells carry when one server runs them all. */
const conversationOf = (session: string) => column(join(dataDir, "attn.db"), "SELECT resume_session_id FROM sessions WHERE id = ?", session)[0] ?? ""

const codexHome = toolHome ? join(toolHome, ".codex") : join(homedir(), ".codex")
const found = (folder: string, name: string, ...options: string[]) => spawnSync("find", [folder, ...options, "-name", name], { encoding: "utf8" }).stdout.split("\n").filter(Boolean)
const codexRollout = (conversation: string) =>
  ["sessions", "archived_sessions"].flatMap((folder) => found(join(codexHome, folder), `rollout-*-${conversation}.jsonl`)).map((path) => readFileSync(path, "utf8")).join("\n")

/** How long Codex waited since `from` to send a conversation's requests again after the provider refused them, which its
 * log names and its rollout does not. */
const codexRetryWaitMs = (conversation: string, from: number) =>
  retryWaitMs(
    found(codexHome, "logs_*.sqlite", "-maxdepth", "1").flatMap((path) =>
      column(path, "SELECT feedback_log_body FROM logs WHERE target = 'codex_core::responses_retry' AND thread_id = ? AND ts >= ?", conversation, Math.floor(from / 1000)),
    ),
  )

const wsctlBinary = join(out, "wsctl")
function wsctl(args: string[], timeoutMs?: number) {
  const r = run(wsctlBinary, args, daemonEnv, { timeoutMs })
  if (r.status !== 0) throw new Error(`wsctl ${args.join(" ")}: ${r.stderr.trim().slice(-400)}`)
  return r.stdout
}

async function startDaemon(codeMode: boolean) {
  const env = { ...baseEnv(), ...(codeMode ? { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "1" } : {}) }
  if (env.CLAUDE_CODE_EXPERIMENTAL_CODE_MODE === daemonEnv.CLAUDE_CODE_EXPERIMENTAL_CODE_MODE && started) return
  if (started) attnRaw(["daemon", "stop"])
  daemonEnv = env
  attnRaw(["daemon", "ensure"])
  if (!started && outposts.length > 0) {
    for (const o of outposts) {
      const added = json(wsctl(["outposts", "--add", o.name, "--destination", o.ssh, "--until", "connected"], OUTPOST_ADD_MS).trim().split("\n").at(-1)!)
      addedOutposts.push(added.outposts.find((row: { name: string }) => row.name === o.name).id)
    }
    if (outpostToolHome) {
      attnRaw(["daemon", "stop"])
      for (const o of outposts) useOutpostToolHome(o, outpostToolHome)
      attnRaw(["daemon", "ensure"])
      await outpostsConnected()
    }
  }
  started = true
}

/** attn refuses a session on an outpost until its profile's Notebook folder synced there once. */
async function afterFirstSync(start: () => void) {
  const deadline = Date.now() + LAUNCH_DEADLINE_MS
  for (;;)
    try {
      return start()
    } catch (error) {
      if (Date.now() > deadline || !/first sync of the Notebook folder/.test((error as Error).message)) throw error
      await wait(POLL_MS)
    }
}

const outpostRows = (): { id: string; state: string }[] => json(wsctl(["outposts"]).trim().split("\n").at(-1)!).outposts
const allConnected = (rows: { id: string; state: string }[]) => addedOutposts.every((id) => rows.find((row) => row.id === id)?.state === "connected")

async function outpostsConnected() {
  const deadline = Date.now() + LAUNCH_DEADLINE_MS
  for (;;) {
    const rows = outpostRows()
    if (allConnected(rows)) return
    if (Date.now() > deadline) throw new Error(`the outposts did not connect: ${JSON.stringify(rows)}`)
    await wait(POLL_MS)
  }
}

/** A dial in flight starts the daemon that a removal stops, so a removal waits for it. The wait is a tripwire: attn-linux
 * connects within 2 s. */
const REMOVE_WAIT_MS = 30_000
function connectBeforeRemoving() {
  for (const deadline = Date.now() + REMOVE_WAIT_MS; Date.now() < deadline; Bun.sleepSync(POLL_MS)) {
    const r = run(wsctlBinary, ["outposts"], daemonEnv)
    if (r.status === 0 && allConnected(json(r.stdout.trim().split("\n").at(-1)!).outposts)) return
  }
  console.error(`the outposts did not connect before their removal: their daemons may keep running`)
}
let started = false
const addedOutposts: string[] = []

const setting = (name: string, value: string) => attnRaw(["settings", "set", name, value])

type Agent = { id: string; directory: string; state: string; label: string; profile: string }
const agents = (): Agent[] => json(attnRaw(["agent", "list", "--json"]))
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
const screen = (session: string) => run(attnBinary, ["agent", "peek", session], daemonEnv).stdout

/** Waits for a new session to reach its prompt, answering a trust screen for the bench's own folder. Claude Code's drops the
 * keys it gets before it is ready, so each poll presses what the screen shows is next. Sigma's TUI
 * drops what is typed before its composer shows (s-rc8kfp), so a Sigma session also waits for the composer on screen. */
const SIGMA_COMPOSER = /❯ type a message/
async function atPrompt(session: string, agent: Harness["agent"]) {
  const deadline = Date.now() + LAUNCH_DEADLINE_MS
  let trusted = false
  while (Date.now() < deadline) {
    const shown = screen(session)
    if (/❯ No, exit\s+Yes, I trust this folder/.test(shown)) wsctl(["input", "--id", session, "--text", "\x1b[B"])
    else if (/❯ Yes, I trust this folder/.test(shown)) wsctl(["input", "--id", session, "--enter"])
    else if (!trusted && /Trust this folder\?|Do you trust the files in this folder\?/.test(shown)) {
      wsctl(["input", "--id", session, "--enter"])
      trusted = true
    } else {
      const me = agents().find((a) => a.id === session)
      if (me && ["idle", "waiting_input"].includes(me.state) && (agent !== "sigma" || SIGMA_COMPOSER.test(shown))) return
    }
    await wait(POLL_MS)
  }
  const state = agents().find((a) => a.id === session)?.state ?? "gone"
  throw new Error(`the session never reached its prompt: ${state}${agent === "sigma" ? ", or Sigma's composer never showed on screen (the bench waits for it until s-rc8kfp keeps Sigma's typeahead)" : ""}`)
}

/** When a turn ends, Claude Code may show a dialog, such as its offer to set up auto mode, over an idle composer or above
 * one. It takes the prompt's Enter as its choice. Esc declines it. */
const DIALOG = /· Esc to cancel\s*$/m
async function declineDialogs(session: string) {
  const deadline = Date.now() + LAUNCH_DEADLINE_MS
  for (let shown = screen(session); DIALOG.test(shown); shown = screen(session)) {
    if (Date.now() > deadline) throw new Error(`a dialog stays over the composer: ${shown.slice(-400)}`)
    wsctl(["input", "--id", session, "--text", "\x1b"])
    await wait(POLL_MS)
  }
}

const transcript = (session: string): any[] =>
  run(attnBinary, ["session", "transcript", session, "--json"], daemonEnv)
    .stdout.split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line))

const isAnswer = (e: any) => e.role === "assistant" || e.kind === "tool_call"
const atRest = ["idle", "waiting_input", "pending_approval"]

/** Waits until the session is at rest and its transcript holds an answer after the first `before` events, or it closed
 * itself. At rest means back at its prompt, or waiting on the user in its harness's own question or approval prompt.
 * A task's limits stop it sooner: its minutes, or its cost since `spent`'s baseline. */
async function settled(session: string, before: number, limits?: Task["limits"], spent?: () => number): Promise<string> {
  const deadline = Date.now() + (limits ? limits.minutes * 60_000 : RUN_DEADLINE_MS)
  let state = ""
  let priced = Date.now()
  while (Date.now() < deadline) {
    await wait(POLL_MS)
    const me = agents().find((a) => a.id === session)
    if (!me) return "closed itself"
    state = me.state
    if (atRest.includes(state) && transcript(session).slice(before).some(isAnswer)) return state
    if (limits && spent && Date.now() - priced > COST_POLL_MS) {
      priced = Date.now()
      if (spent() > limits.usd) throw new Error(`passed the $${limits.usd} limit`)
    }
  }
  throw new Error(limits ? `passed the ${limits.minutes}-minute limit in state ${state}` : `deadline ${RUN_DEADLINE_MS / 1000}s in state ${state}`)
}

/** How often a run with a dollar limit reads its cost: a read is one `attn session show`. */
const COST_POLL_MS = 10_000

/** Claude Code's answer when its auto mode classifier refuses a call. Such a run measures the classifier, so it is void. */
const CLASSIFIER = /denied by the Claude Code auto mode classifier/
function voidOf(events: any[]): string | undefined {
  const denied = events.find((e) => e.kind === "tool_result" && e.is_error && CLASSIFIER.test(String(e.text ?? "")))
  if (!denied) return undefined
  const call = events.find((e) => e.kind === "tool_call" && e.tool_call_id === denied.tool_call_id)
  return `the auto mode classifier denied ${call?.tool_name ?? "a call"}: ${String(call?.text ?? "").slice(0, 160)}`
}

/** The session's own tokens by kind, and `reviewer` for those Codex's auto-review spends beside it. `unpriced` when attn
 * has no price for a model, so `cost` leaves that model out. `incomplete` when attn could not measure all of it. */
type Usage = { input: number; cacheRead: number; cacheWrite: number; output: number; reviewer: number; cost: number; unpriced: boolean; incomplete: boolean; models: string[] }
const NO_USAGE: Usage = { input: 0, cacheRead: 0, cacheWrite: 0, output: 0, reviewer: 0, cost: 0, unpriced: false, incomplete: false, models: [] }
function readUsage(session: string): Usage {
  const entry = json(attnRaw(["session", "show", session, "--json"])).entry.usage
  const models: any[] = entry?.models ?? []
  const own = models.filter((m) => m.purpose === "agent")
  const sum = (rows: any[], f: (m: any) => number) => rows.reduce((a, m) => a + f(m), 0)
  return {
    input: sum(own, (m) => m.input_tokens),
    cacheRead: sum(own, (m) => m.cache_read_tokens),
    cacheWrite: sum(own, (m) => m.cache_write_5m_tokens + m.cache_write_1h_tokens + m.cache_write_unclassified_tokens),
    output: sum(own, (m) => m.output_tokens),
    reviewer: sum(models.filter((m) => m.purpose !== "agent"), (m) => m.total_tokens),
    cost: sum(models, (m) => m.cost_usd ?? 0),
    unpriced: models.some((m) => m.has_unpriced_usage),
    incomplete: entry?.measurement_incomplete === true,
    models: own.map((m) => m.model),
  }
}

/** attn reads usage after the harness writes it, so this waits until two reads agree on a measured total. The limit is a
 * tripwire: a harness that reports nothing leaves zeros, which the run's fault names. */
const USAGE_DEADLINE_MS = 15_000
async function steadyUsage(session: string): Promise<Usage> {
  const deadline = Date.now() + USAGE_DEADLINE_MS
  let last = readUsage(session)
  while (Date.now() < deadline) {
    await wait(1_000)
    const now = readUsage(session)
    if (now.output > 0 && JSON.stringify(now) === JSON.stringify(last)) return now
    last = now
  }
  return last
}

const since = (now: Usage, before: Usage): Usage => ({
  ...now,
  input: now.input - before.input,
  cacheRead: now.cacheRead - before.cacheRead,
  cacheWrite: now.cacheWrite - before.cacheWrite,
  output: now.output - before.output,
  reviewer: now.reviewer - before.reviewer,
  cost: now.cost - before.cost,
})

const onPlace = (place: Place, command: string) => (place.ssh ? run("ssh", [place.ssh, command], process.env) : run("bash", ["-c", command], daemonEnv)).stdout

/** What the harness recorded of the conversations in a run's folder: Claude Code, also under Sigma's Claude path, in its
 * conversation files, and Codex in its rollouts, here their tools and usage only. Sigma's own loop keeps no such file. */
function harnessRecord(cell: Cell, directory: string, startedAt: number): any[] {
  const newer = `-newermt @${Math.floor(startedAt / 1000) - 1}`
  if (cell.harness.agent === "codex") {
    const home = cell.place.ssh ? `${outpostToolHome ?? "~"}/.codex` : codexHome
    return onPlace(cell.place, `find ${home}/sessions ${home}/archived_sessions -name 'rollout-*.jsonl' ${newer} -print0 2>/dev/null | xargs -0 -r grep -lF '"cwd":"${directory}"' | xargs -r grep -hE '"type":"(session_meta|additional_tools|token_usage_record|world_state)"'`).split("\n").filter(Boolean).map((line) => JSON.parse(line))
  }
  const claudeHome = cell.place.ssh ? outpostToolHome : toolHome
  const home = claudeHome ? join(claudeHome, ".claude") : "~/.claude"
  const folder = directory.replace(/[^a-zA-Z0-9]/g, "-")
  return onPlace(cell.place, `find ${home}/projects/${folder} -maxdepth 1 -name '*.jsonl' ${newer} -print0 2>/dev/null | xargs -0 -r cat`).split("\n").filter((line) => line.startsWith("{")).map((line) => JSON.parse(line))
}

/** Whether the conversation started with attn's tools, as Claude Code's `mcp_instructions_delta` or `deferred_tools_delta`
 * or Codex's `additional_tools` shows. */
function toolsHeld(cell: Cell, record: any[]): "on" | "off" | "unknown" {
  if (cell.harness.agent === "codex") {
    const loaded = record.filter((l) => l.payload?.type === "additional_tools")
    const deferred = record.filter((l) => l.type === "world_state" && l.payload?.state?.tools)
    if (loaded.length === 0 && deferred.length === 0) return "unknown"
    const attn = loaded.some((l) => JSON.stringify(l).includes("mcp__attn")) || deferred.some((l) => Object.keys(l.payload.state.tools).some((name) => name.startsWith("mcp__attn")))
    return attn ? "on" : "off"
  }
  if (record.length === 0) return "unknown"
  const added = record.map((l) => l.attachment).filter((a) => a?.type === "mcp_instructions_delta" || a?.type === "deferred_tools_delta")
  return added.some((a) => (a.addedNames ?? []).some((n: string) => n === "attn" || n.startsWith("mcp__attn"))) ? "on" : "off"
}

/** A Codex that does not load the user's own skills, which it reads from HOME whatever CODEX_HOME says, and whose commands
 * skip the login shell, where a user's profile can put an installed attn before the one the bench runs. */
function plainCodexScript(place: Place, codex: string) {
  const skills = onPlace(place, 'find -L "$HOME/.agents/skills" -name SKILL.md 2>/dev/null').split("\n").filter(Boolean)
  const off = skills.map((path) => `{path=${JSON.stringify(path)},enabled=false}`).join(",").replace(/'/g, "'\\''")
  return `#!/bin/bash\n${place.ssh ? "" : homeExports()}\nexec '${codex}' -c allow_login_shell=false -c 'skills.config=[${off}]' "$@"\n`
}

/** Settings each Claude Code run gets beside attn's. A session must not publish a claude.ai page into the account the bench
 * home is signed in to, so a hook refuses the artifact server's publish calls when they are made. The server and its tools
 * stay in the session's sight, so what a brief's session can choose does not change. Other agents' processes run on this
 * machine, so a hook refuses a shell command or code-mode script that kills by name or pattern: pkill, killall, or kill fed by
 * pgrep or pidof. */
const BENCH_HOOKS = {
  PreToolUse: [
    {
      matcher: ["publish_files", "publish_version", "create_from_type"].map((tool) => `mcp__claude-artifacts__${tool}`).join("|"),
      hooks: [{ type: "command", command: "echo 'Publishing pages is turned off on this machine.' >&2; exit 2" }],
    },
    {
      matcher: "Bash|REPL",
      hooks: [
        {
          type: "command",
          command:
            "cmd=$(jq -r '.tool_input.command // .tool_input.code // empty'); if printf '%s' \"$cmd\" | grep -qwE 'pkill|killall' || { printf '%s' \"$cmd\" | grep -qwE 'pgrep|pidof' && printf '%s' \"$cmd\" | grep -qw kill; }; then echo 'Killing processes by name or pattern is turned off on this machine, which other agents share. Kill only a PID you started, such as the one $! gave you.' >&2; exit 2; fi",
        },
      ],
    },
  ],
}

/** Stops the processes a run left behind: those whose working folder is inside the run's work folder `root`, found by
 * /proc/<pid>/cwd and never by name. Answers each as its pid and command line. */
function stopLeftovers(root: string, ssh?: string): string[] {
  if (!/^\/[^/]+\/./.test(root)) throw new Error(`refusing to stop processes under ${JSON.stringify(root)}: a run's work folder is an absolute path at least two folders deep`)
  const script = `for d in /proc/[0-9]*; do c=$(readlink "$d/cwd" 2>/dev/null) || continue; case "$c/" in "$1"/*) p=\${d#/proc/}; echo "$p $(tr '\\0' ' ' <"$d/cmdline" 2>/dev/null)"; kill -KILL "$p" 2>/dev/null;; esac; done`
  const r = ssh ? run("ssh", [ssh, "bash", "-s", "--", root], process.env, { stdin: script }) : run("bash", ["-s", "--", root], process.env, { stdin: script })
  return r.stdout.split("\n").filter(Boolean)
}

/** A Claude Code that gets `settings` merged into the settings attn passes on the command line, whose hooks it keeps. Only
 * those settings beat the user's `env`, which beats the process environment. */
function claudeScript(claude: string, exports: string, settings: object) {
  return `#!/bin/bash
${exports}
add=$(cat <<'SETTINGS'
${JSON.stringify(settings)}
SETTINGS
)
args=("$@")
found=
for i in "\${!args[@]}"; do
  if [ "\${args[$i]}" = --settings ]; then
    args[$((i + 1))]=$(jq -c --argjson add "$add" '. as $s | ($add * $s) | .hooks.PreToolUse = (($s.hooks.PreToolUse // []) + $add.hooks.PreToolUse)' <<<"\${args[$((i + 1))]}") || exit 1
    found=1
  fi
done
[ -n "$found" ] || args+=(--settings "$add")
exec '${claude}' "\${args[@]}"
`
}

const plainCodex = join(out, "codex-without-user-skills")
const plainClaude = join(out, "claude-code-mode-off")
const homeClaude = join(out, "claude-in-tool-home")
/** attn starts an agent with the login shell's environment and its own variables, not the daemon's, so the home's wrappers
 * carry the tool home themselves. Unless `--connectors on`, they also leave out the claude.ai connectors of the account
 * Claude Code is signed in to, so a run measures attn and not what one account connected: with them, a session asked for
 * a game published a claude.ai artifact instead. */
function homeExports() {
  const vars = [
    ...(connectors === "off" ? ["ENABLE_CLAUDEAI_MCP_SERVERS=false"] : []),
    ...(toolHome ? [`CLAUDE_CONFIG_DIR='${join(toolHome, ".claude")}'`, `CODEX_HOME='${join(toolHome, ".codex")}'`, `SIGMA_HOME='${join(toolHome, ".sigma")}'`] : []),
  ]
  return vars.length === 0 ? "" : `export ${vars.join(" ")}`
}
function writeHomeWrappers() {
  const found = (name: string) => spawnSync("bash", ["-c", `command -v ${name}`], { encoding: "utf8" }).stdout.trim()
  writeFileSync(plainCodex, plainCodexScript({ name: "home" }, found("codex")), { mode: 0o755 })
  writeFileSync(plainClaude, claudeScript(found("claude"), homeExports(), { env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "0" }, hooks: BENCH_HOOKS }), { mode: 0o755 })
  writeFileSync(homeClaude, claudeScript(found("claude"), homeExports(), { hooks: BENCH_HOOKS }), { mode: 0o755 })
}

function outpostShell(o: { name: string; ssh: string }, command: string, stdin?: string) {
  const r = run("ssh", [o.ssh, command], process.env, { stdin })
  if (r.status !== 0) throw new Error(`on outpost ${o.name}: ${command.slice(0, 200)} exited ${r.status}: ${(r.stdout + r.stderr).trim().slice(0, 600)}`)
  return r.stdout
}

/** An outpost's daemon starts over ssh with the environment a login gives it, so the bench restarts it with the tool home
 * while the home is not dialing it, and the home's next dial finds it running. Its executables are the outpost's own machine settings. */
function useOutpostToolHome(o: { name: string; ssh: string }, home: string) {
  const bin = `${home}/bench-bin`
  const env = { ATTN_INSTANCE: instance, ATTN_HEADLESS_TASKS: "off", ATTN_TOOL_HOME: home, CLAUDE_CONFIG_DIR: `${home}/.claude`, CODEX_HOME: `${home}/.codex`, SIGMA_HOME: `${home}/.sigma`, DISABLE_AUTOUPDATER: "1" }
  const attn = `env -u SSH_CONNECTION -u SSH_CLIENT -u SSH_TTY ${Object.entries(env).map(([k, v]) => `${k}='${v}'`).join(" ")} ~/.local/share/attn-outpost-instances/${instance}/attn`
  outpostShell(o, `mkdir -p '${bin}' && cat > '${bin}/claude' && chmod +x '${bin}/claude'`, claudeScript(`${home}/bin/claude`, "", { env: { CLAUDE_CODE_EXPERIMENTAL_CODE_MODE: "0" }, hooks: BENCH_HOOKS }))
  outpostShell(o, `cat > '${bin}/codex' && chmod +x '${bin}/codex'`, plainCodexScript(o, `${home}/bin/codex`))
  outpostShell(o, `${attn} daemon stop && ${attn} daemon ensure && ${attn} settings set claude_executable '${bin}/claude' && ${attn} settings set codex_executable '${bin}/codex'`)
}

const pinned = (harness: Harness) => harness.model.split("/").at(-1)!

/** Why a run measures something other than its cell, if it does. */
function faultOf(cell: Cell, held: string, used: Usage, events: any[]): string {
  if (cell.harness.agent === "claude" && !cell.harness.codeMode && events.some((e) => e.tool_name === "REPL")) return "Claude Code ran in code mode"
  if (held === "off") return "the session launched without attn's tools"
  const other = used.models.filter((m) => m !== pinned(cell.harness))
  if (cell.harness.model && (used.models.length === 0 || other.length > 0)) return `pinned ${pinned(cell.harness)}, but attn reports ${used.models.join(", ") || "no model"}`
  return ""
}

let profiles = 0

/** `fault` says why a run measures something other than its cell, such as another model; such a run fails and stays out
 * of the comparisons. `launchMs` is from the run's start to the prompt being typed; `turnMs` from its Enter to settled, and
 * `retryMs` is how long Codex waited in it for the provider to take a request again. */
type RunResult = { task: string; cell: string; n: number; pass: boolean; why: string; fault: string; void?: string; view?: ViewScore; unasked?: Unasked; ended: string; toolsHeld: string; missed: string[]; metrics: Metrics; requests?: Requests; usage: Usage; launchMs: number; turnMs: number; retryMs: number; rerun?: Rerun; latch?: string; thinking?: number }
/** A run whose prompt never reached the agent runs once more in its place; `rerun` keeps the first try's reason and cost. */
type Rerun = { why: string; cost: number }
const NEVER_REACHED = "the prompt never reached the agent"

async function judged(task: Task, w: World, calls: Call[], ended: string): Promise<Check> {
  try {
    return await task.check(w, calls, ended)
  } catch (error) {
    return { pass: false, why: `the check failed: ${(error as Error).message}` }
  }
}

/** A run with the app stopped at a limit is still scored, a view's picture judged, and fails. */
const stoppedView = (v: Check, stopped: string): Check => ({ pass: false, why: stopped, ...(v.fault ? { fault: v.fault } : {}), ...(v.view ? { view: { ...v.view, outcome: false, outcomeWhy: stopped } } : {}), ...(v.unasked ? { unasked: v.unasked } : {}) })

/** Points new sessions of `cell`'s harness at its model, effort and executable. */
function harnessSettings(cell: Cell) {
  current = cell
  setting(`default_model_${cell.harness.agent}`, cell.harness.model)
  setting(`default_effort_${cell.harness.agent}`, cell.harness.effort)
  if (cell.harness.agent === "claude") setting("claude_executable", standIn ? MOCK_AGENT : cell.harness.codeMode ? homeClaude : plainClaude)
  if (cell.harness.agent === "codex") setting("codex_executable", plainCodex)
  if (cell.harness.agent === "sigma") setting("sigma_enabled", "true")
}
let current: Cell | undefined

/** The rubric's judge: a fresh Claude Code session on JUDGE_MODEL in the run's profile, started as the runs are, since the
 * subscription refuses `claude -p`. It works in a folder of its own that holds only the picture and its prompt, which
 * goes in as a file because the composer takes one line. The run's own sessions start only after it is gone. */
const askJudge: Judge = async ({ picture, prompt, profile }) => {
  const dir = mkdtempSync(join(workRoot, "judge-"))
  copyFileSync(picture, join(dir, "tile.png"))
  writeFileSync(join(dir, "judge.md"), prompt)
  setting("default_model_claude", JUDGE_MODEL)
  setting("claude_executable", plainClaude)
  const session = crypto.randomUUID()
  try {
    wsctl(["add-session", "--cwd", dir, "--agent", "claude", "--profile", profile, "--label", "judge", "--id", session])
    await atPrompt(session, "claude")
    await declineDialogs(session)
    wsctl(["input", "--id", session, "--text", "Read ./judge.md and do what it says."])
    await wait(500)
    wsctl(["input", "--id", session, "--enter"])
    await settled(session, 0, JUDGE_LIMITS, () => readUsage(session).cost)
    const text = String(transcript(session).findLast((e) => e.role === "assistant")?.text ?? "")
    const used = await steadyUsage(session)
    return { text, cost: used.cost, models: used.models }
  } finally {
    run(wsctlBinary, ["rm-session", "--id", session], daemonEnv)
    if (current) harnessSettings(current)
  }
}

/** Judges each finished pass's stored pictures again, in a profile of its own, and writes `results-rubric<N>.json` and
 * `table-rubric<N>.md` beside the pass's own. */
async function rejudgeAll() {
  await startDaemon(false)
  const created = json(wsctl(["request", "--json", JSON.stringify({ cmd: "profile_create", request_id: crypto.randomUUID(), name: "bench rejudge" }), "--event", "profile_action_result"]))
  if (!created.success) throw new Error(`profile_create bench rejudge: ${created.error}`)
  const profile = created.profile.id
  const notebook = join(workRoot, "notebook-rejudge")
  mkdirSync(notebook, { recursive: true })
  attnRaw(["settings", "set", "notebook.root", notebook, "--profile", profile])
  attnRaw(["onboarding", "done", "--profile", profile])
  for (const folder of rejudging) {
    const stored = JSON.parse(readFileSync(join(folder, "results.json"), "utf8"))
    const results: RunResult[] = stored.results
    for (const r of results) {
      if (!r.view || r.void) continue
      r.view = await rejudge(r.view, profile, askJudge)
      if (!r.fault) Object.assign(r, { pass: r.view.outcome, why: r.view.outcomeWhy })
      console.error(`${r.task} #${r.n}: rubric ${r.view.rubricScore.toFixed(2)} judge ${r.view.judgeCost.toFixed(3)}${r.view.unjudged ? ` unjudged: ${r.view.unjudged}` : ""}`)
    }
    writeFileSync(join(folder, `results-rubric${RUBRIC_VERSION}.json`), JSON.stringify(stored, null, 1))
    const report = `${viewTables(results)}\n${pictures(results, folder)}\n`
    writeFileSync(join(folder, `table-rubric${RUBRIC_VERSION}.md`), report)
    console.log(`${folder}\n\n${report}`)
  }
}

async function runOnce(cell: Cell, task: Task, n: number, again = false): Promise<RunResult> {
  const attempt = again ? `${n}-again` : String(n)
  const evidence = join(out, task.id, cell.id.replace(/ /g, "_"), attempt)
  mkdirSync(evidence, { recursive: true })
  const started = Date.now()
  const label = `${task.id}-${cell.harness.agent}-${attempt}`
  const local = join(workRoot, `${task.id}-${cell.id.replace(/\W+/g, "-")}-${attempt}`)
  mkdirSync(local, { recursive: true })
  const remote = cell.place.ssh && `/tmp/attn-agent-bench/${stamp}/${local.split("/").at(-1)}`
  if (remote) run("ssh", [cell.place.ssh!, "mkdir", "-p", remote], process.env)
  const folder = task.stage?.(local) ?? local
  if (standIn) writeFileSync(join(folder, ".attn-mock-agent.json"), readFileSync(standIn, "utf8").replaceAll("{{repository}}", repository))
  if (remote && task.stage) {
    const copied = spawnSync("bash", ["-c", 'set -o pipefail; tar -C "$0" -cf - . | ssh "$1" tar -C "$2" -xf -', folder, cell.place.ssh!, remote], { encoding: "utf8" })
    if (copied.status !== 0) throw new Error(`staging ${task.id} on ${cell.place.name}: ${copied.stderr.trim()}`)
  }
  const dir = remote ?? folder
  const profileName = `bench ${++profiles} ${task.id} ${cell.id}`
  const mine = () => agents().filter((a) => a.profile === profileName)
  let session = ""
  let directory = dir
  let ended = ""
  let events: any[] = []
  let baseline = NO_USAGE
  let turn = { at: 0, launchMs: 0, turnMs: 0 }
  try {
    const created = json(wsctl(["request", "--json", JSON.stringify({ cmd: "profile_create", request_id: crypto.randomUUID(), name: profileName }), "--event", "profile_action_result"]))
    if (!created.success) throw new Error(`profile_create ${profileName}: ${created.error}`)
    const profile = created.profile.id
    const notebook = join(workRoot, `notebook-${profiles}`)
    mkdirSync(notebook, { recursive: true })
    attnRaw(["settings", "set", "notebook.root", notebook, "--profile", profile])
    if (task.app) {
      attnRaw(["onboarding", "done", "--profile", profile])
      await app!.show(profile)
    }
    if (task.launch === "chief") {
      attnRaw(["onboarding", "done", "--profile", profile])
      directory = json(attnRaw(["crew", "list", "--profile", profile, "--json"])).find((m: any) => m.chief).home_dir
      session = json(attnRaw(["crew", "start", "chief", "--agent", cell.harness.agent, "--profile", profile, "--json"])).session_id
    } else {
      session = crypto.randomUUID()
      const spawned = ["add-session", "--cwd", dir, "--agent", cell.harness.agent, "--profile", profile, "--label", label, "--id", session, ...(remote ? ["--host", cell.place.name] : []), ...(task.app ? ["--place"] : [])]
      if (remote) await afterFirstSync(() => wsctl(spawned))
      else wsctl(spawned)
    }
    await atPrompt(session, cell.harness.agent)
    const terminals: string[] = json(attnRaw(["terminal", "ls", "--all", "--session", session, "--json"])).filter((t: any) => t.session_id === session).map((t: any) => t.terminal_id)
    if (task.launch === "chief") await settled(session, 0)
    const scoped = (args: string[], who?: string) => [...args, ...(who ? ["--session", who] : takesProfile(args) ? ["--profile", profile] : [])]
    const w: World = {
      dir,
      profile,
      session,
      state: {},
      attn: (args, opts = {}) => attnRaw(scoped(args, opts.session), { stdin: opts.stdin, cwd: opts.cwd }),
      instance: (args) => attnRaw(args),
      attnJson: (args, opts = {}) => json(attnRaw(scoped([...args, "--json"], opts.session), { stdin: opts.stdin })),
      sh: (command, stdin) => {
        const r = remote ? run("ssh", [cell.place.ssh!, `cd '${remote}' && ${command}`], process.env, { stdin }) : run("bash", ["-c", command], process.env, { stdin, cwd: dir })
        return { out: `${r.stdout}${r.stderr}`, code: r.status }
      },
      spawnShell: async (name) => {
        const id = crypto.randomUUID()
        wsctl(["add-session", "--cwd", local, "--agent", "shell", "--profile", profile, "--label", name, "--id", id])
        return id
      },
      sessions: mine,
      screen,
      answer: () => String(transcript(session).findLast((e) => e.role === "assistant")?.text ?? ""),
      trustForCodex: (folder) => {
        if (cell.harness.agent !== "codex") return
        const entry = `\n[projects.${JSON.stringify(folder)}]\ntrust_level = "trusted"\n`
        if (remote) outpostShell({ name: cell.place.name, ssh: cell.place.ssh! }, `cat >> '${outpostToolHome}/.codex/config.toml'`, entry)
        else appendFileSync(join(codexHome, "config.toml"), entry)
      },
      opened: () => column(join(dataDir, "attn.db"), "SELECT path FROM file_activity WHERE source = 'opened' AND session_id = ? ORDER BY last_at DESC", session),
      delegated: async (folder, calls) => {
        const deadline = Date.now() + DELEGATE_DEADLINE_MS
        const there = () => mine().filter((a) => a.directory === folder && a.id !== session)
        if (!calls.some((c) => isCommand(c, "delegate") && c.refused === undefined)) return there()
        while (there().length === 0 && Date.now() < deadline) await wait(POLL_MS)
        return there()
      },
      mermaid: drawsMermaid,
      evidence,
      events: () => events,
    }
    const prompt = await task.setup(w)
    const before = transcript(session).length
    const toolLog = () => toolOutcomes(readFileSync(join(dataDir, "daemon.log"), "utf8"), session)
    const loggedBefore = remote ? 0 : toolLog().length
    if (before > 0) baseline = await steadyUsage(session)
    await declineDialogs(session)
    wsctl(["input", "--id", session, "--text", prompt])
    await wait(500)
    turn = { at: Date.now(), launchMs: Date.now() - started, turnMs: 0 }
    wsctl(["input", "--id", session, "--enter"])
    let stopped = ""
    try {
      ended = await settled(session, before, task.limits, () => since(readUsage(session), baseline).cost)
    } catch (error) {
      stopped = ended = (error as Error).message
      if (task.limits) wsctl(["input", "--id", session, "--text", "\x1b"])
    }
    turn.turnMs = Date.now() - turn.at
    events = transcript(session).slice(before)
    const conversation = remote ? "" : conversationOf(session)
    const records: Records | undefined = remote
      ? undefined
      : { tools: toolLog().slice(loggedBefore), cli: cliRuns(readFileSync(cliLog, "utf8")).filter((c) => c.at >= turn.at && (c.conversation ? c.conversation === conversation : terminals.includes(c.terminal))) }
    const calls = attnCalls(events, records)
    const verdict: Check = !stopped ? await judged(task, w, calls, ended) : task.app ? stoppedView(await judged(task, w, calls, ended), stopped) : { pass: false, why: stopped }
    const voided = task.limits ? voidOf(events) : undefined
    const used = since(await steadyUsage(session), baseline)
    const record = harnessRecord(cell, directory, started)
    const held = toolsHeld(cell, record)
    const requests = (cell.harness.agent === "codex" ? codexRequests : claudeRequests)(record, before > 0 ? turn.at : 0)
    const latched = cell.harness.agent === "codex" ? {} : { latch: claudeLatch(record), thinking: claudeThinking(record, before > 0 ? turn.at : 0) }
    const notSent = cell.harness.agent === "codex" ? 0 : claudeNotSent(record, before > 0 ? turn.at : 0)
    const codex = cell.harness.agent === "codex" && !remote
    const retryMs = codex ? Math.min(codexRetryWaitMs(conversation, turn.at), turn.turnMs) : 0
    const missed = records ? unrecorded(codex ? codexRuns(codexRollout(conversation), turn.at) : shellRuns(events), records) : []
    const fault = !events.some((e) => e.role === "user")
      ? NEVER_REACHED
      : stopped && retryMs > 0
        ? `the provider made Codex wait ${Math.round(retryMs / 1000)}s`
        : records?.cli.length === 0 && missed.length > 0
          ? "the session ran an attn the bench did not record"
          : faultOf(cell, held, used, events) || (verdict.fault ?? "")
    const result: RunResult = {
      task: task.id, cell: cell.id, n, pass: verdict.pass && !fault, why: fault ? `bench: ${fault}; ${verdict.why}` : verdict.why, fault, ended, ...(voided ? { void: voided } : {}), ...(verdict.view ? { view: verdict.view } : {}), ...(verdict.unasked ? { unasked: verdict.unasked } : {}),
      toolsHeld: held, missed, metrics: metrics(events, calls, blockedRuns(records), notSent), requests, usage: used, launchMs: turn.launchMs, turnMs: turn.turnMs, retryMs, ...latched,
    }
    writeFileSync(join(evidence, "calls.json"), JSON.stringify(calls, null, 1))
    if (records) writeFileSync(join(evidence, "records.json"), JSON.stringify(records, null, 1))
    if (ended !== "closed itself") writeFileSync(join(evidence, "asks.json"), JSON.stringify(w.attnJson(["ask", "list"], { session }), null, 1))
    writeFileSync(join(evidence, "result.json"), JSON.stringify(result, null, 1))
    return result
  } catch (error) {
    const fault = (error as Error).message
    return { task: task.id, cell: cell.id, n, pass: false, why: `bench: ${fault}`, fault, ended, toolsHeld: "unknown", missed: [], metrics: metrics(events, []), usage: NO_USAGE, launchMs: turn.launchMs, turnMs: turn.turnMs, retryMs: 0 }
  } finally {
    if (session) {
      writeFileSync(join(evidence, "screen.txt"), screen(session))
      writeFileSync(join(evidence, "transcript.jsonl"), events.map((e) => JSON.stringify(e)).join("\n") + "\n")
    }
    for (const a of mine()) run(wsctlBinary, ["rm-session", "--id", a.id], daemonEnv)
    const left = stopLeftovers(remote || local, cell.place.ssh)
    if (left.length > 0) {
      writeFileSync(join(evidence, "left-running.txt"), left.join("\n") + "\n")
      console.error(`stopped ${left.length} process(es) ${label} left running in its work folder: ${left.join("; ")}`)
    }
    task.restore?.((args, stdin) => attnRaw(args, { stdin }))
  }
}

const median = (xs: number[]) => {
  const s = [...xs].sort((a, b) => a - b)
  return s.length === 0 ? 0 : s.length % 2 ? s[(s.length - 1) / 2]! : (s[s.length / 2 - 1]! + s[s.length / 2]!) / 2
}

const latchName = (r: RunResult) => (r.latch === undefined ? "none" : r.latch === "" ? "empty" : r.latch)
const latches = (rs: RunResult[]) => {
  const counts = new Map<string, number>()
  for (const r of rs) counts.set(latchName(r), (counts.get(latchName(r)) ?? 0) + 1)
  return [...counts].map(([name, n]) => `${n}× ${name}`).join(", ")
}

function table(results: RunResult[]) {
  const lines = [
    `Latch: ${latches(results)}`,
    "",
    `${[...new Set(tasks.map(runsOf))].join(" or ")} run(s) per cell on instance ${instance}, attn ${attnRaw(["version"]).trim()}, claude.ai connectors ${connectors}, ${new Date().toISOString().slice(0, 10)}. Turns, reqs (API requests), first k (the first request's input tokens), tokens in thousands (uncached input, cache reads, cache writes), output tokens, calls and seconds are medians per run. Tool and CLI show calls, then failed ones in parentheses. Blocked is commands a Codex sandbox kept from attn, and denied is calls holding an attn command or tool that Claude Code refused to run. Neither counts as CLI calls. Usage is calls refused because their arguments did not fit, on either surface. Help is --help reads, ref is skill and guide reads. Latch is the runs under each atis-latch value of Claude Code's record, set on the provider's side (none: the record held none), and think k the thinking tokens. Cost is the mean per run at API prices, as attn accounts it; "+ unpriced" marks a model attn has no price for. Runs whose fault says they measured something else fail. A run whose usage attn could not measure whole is marked and left out of tokens and cost, and one that waited for the provider out of the seconds.`,
    "",
    "| task | harness | models | place | pass | turns | reqs | first k | in k | read k | write k | out | tool | CLI | blocked | denied | usage | searches | help | ref | turn s | latch | think k | cost/run | failures |",
    "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
  ]
  for (const task of tasks)
    for (const cell of cells) {
      const rs = results.filter((r) => r.task === task.id && r.cell === cell.id)
      if (rs.length === 0) continue
      const m = (f: (r: RunResult) => number) => median(rs.map(f))
      const measured = rs.filter((r) => !r.usage.incomplete && r.usage.models.length > 0)
      const used = (f: (u: Usage) => number) => median(measured.map((r) => f(r.usage)))
      const k = (f: (u: Usage) => number) => (measured.length === 0 ? "-" : (used(f) / 1000).toFixed(1))
      const requested = rs.flatMap((r) => r.requests ?? [])
      const req = (f: (q: Requests) => number) => (requested.length === 0 ? "-" : String(+median(requested.map(f)).toFixed(1)))
      const missed = rs.filter((r) => r.missed.length > 0).map((r) => `#${r.n} unrecorded: ${r.missed.join(", ")}`)
      const unmeasured = rs.filter((r) => !measured.includes(r)).map((r) => `#${r.n} usage incomplete`)
      const timed = rs.filter((r) => r.retryMs === 0)
      const waited = rs.filter((r) => r.retryMs > 0).map((r) => `#${r.n} waited ${Math.round(r.retryMs / 1000)}s for the provider`)
      const fails = rs.filter((r) => !r.pass).map((r) => `#${r.n}: ${r.why}`.slice(0, 160).replace(/\|/g, "/"))
      const denied = rs.filter((r) => r.metrics.harnessDenied > 0).map((r) => `#${r.n} Claude Code denied ${r.metrics.harnessDenied} attn call${r.metrics.harnessDenied === 1 ? "" : "s"}`)
      const reruns = rs.filter((r) => r.rerun).map((r) => `#${r.n} ran again: ${r.rerun!.why}`.slice(0, 160).replace(/\|/g, "/"))
      const cli = rs.filter((r) => r.metrics.cliCalls > 0).map((r) => `#${r.n} used the CLI`)
      lines.push(
        `| ${task.id} | ${cell.harness.name} | ${[...new Set(rs.flatMap((r) => r.usage.models))].join(" ") || "-"} | ${cell.place.name} | ${rs.filter((r) => r.pass).length}/${rs.length} | ${m((r) => r.metrics.turns)} | ${req((q) => q.count)} | ${req((q) => q.firstTokens / 1000)} | ${k((u) => u.input)} | ${k((u) => u.cacheRead)} | ${k((u) => u.cacheWrite)} | ${measured.length === 0 ? "-" : used((u) => u.output)} | ${m((r) => r.metrics.toolCalls)} (${m((r) => r.metrics.toolRefusals)}) | ${m((r) => r.metrics.cliCalls)} (${m((r) => r.metrics.cliFailures)}) | ${m((r) => r.metrics.sandboxBlocked)} | ${m((r) => r.metrics.harnessDenied)} | ${m((r) => r.metrics.usageRefusals)} | ${m((r) => r.metrics.searches)} | ${m((r) => r.metrics.cliHelpReads)} | ${m((r) => r.metrics.referenceReads)} | ${timed.length === 0 ? "-" : (median(timed.map((r) => r.turnMs)) / 1000).toFixed(1)} | ${latches(rs)} | ${rs.some((r) => r.thinking !== undefined) ? (median(rs.flatMap((r) => r.thinking ?? [])) / 1000).toFixed(1) : "-"} | ${measured.length === 0 ? "-" : `$${(measured.reduce((a, r) => a + r.usage.cost, 0) / measured.length).toFixed(3)}`}${rs.some((r) => r.usage.unpriced) ? " + unpriced" : ""} | ${[...fails, ...reruns, ...cli, ...denied, ...unmeasured, ...waited, ...missed].join("<br>") || "-"} |`,
      )
    }
  return lines.join("\n")
}

/** A 95% percentile interval for the mean of `xs`, from 10,000 resamples with a fixed seed. */
function interval(xs: number[]): [number, number] {
  let state = 1
  const next = () => {
    state = (state * 1664525 + 1013904223) >>> 0
    return state / 2 ** 32
  }
  const means = Array.from({ length: 10_000 }, () => xs.reduce((a) => a + xs[Math.floor(next() * xs.length)]!, 0) / xs.length).sort((a, b) => a - b)
  return [means[Math.floor(means.length * 0.025)]!, means[Math.floor(means.length * 0.975)]!]
}

/** D22 asks one way, whether Sigma is worse. Five pairs all worse come by chance 0.5^5 = 3% of the time, four 6%, so a
 * verdict at 95% needs five. */
const D22_PAIRS = 5

const strata: [string, Task[]][] = [["the tasks", [...TASKS, ...HARDER_TASKS]], ["the ask tasks", ASK_TASKS], ["the probes", PROBES]]

/** D22, with the task as the paired unit: over a group of tasks, Sigma's mean pass-rate difference to Claude Code and to
 * Codex per setting and place. It fails when the 95% interval lies below zero. A task flags for a rerun only on a clear
 * gap: Sigma in at most 1 of 3 runs against every run of the other. Faulted runs are left out. */
function judgeD22(results: RunResult[]) {
  const lines: string[] = []
  const rate = (cell: Cell, task: Task) => {
    const rs = results.filter((r) => r.task === task.id && r.cell === cell.id && !r.fault)
    return rs.length === 0 ? undefined : { rate: rs.filter((r) => r.pass).length / rs.length, n: rs.length }
  }
  const points = (x: number) => `${x >= 0 ? "+" : ""}${(x * 100).toFixed(0)}`
  for (const sigma of cells.filter((c) => c.harness.agent === "sigma"))
    for (const other of cells.filter((c) => c.harness.agent !== "sigma" && c.place.name === sigma.place.name)) {
      const against = `${sigma.place.name}: ${sigma.harness.name} against ${other.harness.name}`
      for (const [group, members] of strata) {
        const pairs = tasks.filter((t) => members.includes(t)).flatMap((task) => {
          const [s, o] = [rate(sigma, task), rate(other, task)]
          return s && o ? [{ task, s, o, gap: s.rate - o.rate }] : []
        })
        if (pairs.length === 0) continue
        const [low, high] = interval(pairs.map((p) => p.gap))
        const mean = pairs.reduce((a, p) => a + p.gap, 0) / pairs.length
        const verdict = pairs.length < D22_PAIRS ? `too few pairs for a verdict (${D22_PAIRS} needed)` : high < 0 ? "FAILS" : "holds"
        lines.push(`${verdict}  ${group}, ${against}: ${points(mean)} points (95% ${points(low)} to ${points(high)}) over ${pairs.length} tasks, better on ${pairs.filter((p) => p.gap > 0).length}, worse on ${pairs.filter((p) => p.gap < 0).length}`)
        for (const p of pairs.filter((p) => Math.min(p.s.n, p.o.n) >= 3 && p.s.rate <= 1 / 3 && p.o.rate === 1))
          lines.push(`RERUN  ${p.task.id}, ${against}: ${Math.round(p.s.rate * p.s.n)}/${p.s.n} against ${p.o.n}/${p.o.n}`)
      }
    }
  const faults = results.filter((r) => r.fault).length
  if (faults > 0) lines.push(`${faults} faulted run(s) left out`)
  return lines.length === 0 ? "D22 not judged: the run had no Sigma cell beside a Claude Code or Codex cell." : `D22 (Sigma at least as often right as Claude Code and Codex, paired by task):\n${lines.join("\n")}`
}

/** A sheet of the tuned view runs' pictures, labelled by brief and run, beside the tables, and one of the held-out runs'
 * apart, so a report a round's Builder reads can leave the held-out pictures out. */
function pictures(results: RunResult[], folder = out) {
  const heldOut = (r: RunResult) => BRIEFS.some((b) => b.heldOut && b.id === r.view?.brief)
  return [sheetOf(results.filter((r) => !heldOut(r)), join(folder, "pictures.png")), sheetOf(results.filter(heldOut), join(folder, "pictures-held-out.png"))].filter(Boolean).join("\n")
}
function sheetOf(results: RunResult[], sheet: string) {
  const shown = results.filter((r) => r.view?.picture)
  if (shown.length === 0) return ""
  const args = shown.flatMap((r) => ["-label", `${r.view!.brief} #${r.n} ${r.void ? "void" : r.view!.outcome ? "pass" : "fail"} ${r.view!.rubricScore.toFixed(2)}`, r.view!.picture!])
  const made = spawnSync("montage", [...args, "-geometry", "480x480>+8+8", "-tile", "6x", "-background", "#202020", "-fill", "white", sheet], { encoding: "utf8" })
  return made.status === 0 ? `Pictures: ${sheet}` : `montage failed: ${made.stderr.trim()}`
}

/** Codex saves a trust entry for each folder whose trust screen the bench answered; remove the ones under this run's
 * work root, so the harness home keeps only what it had. */
function withoutTrust(config: string, root: string) {
  const kept: string[] = []
  let dropping = false
  for (const line of config.split("\n")) {
    if (line.startsWith("[")) dropping = line.startsWith(`[projects."${root}`)
    if (!dropping) kept.push(line)
  }
  return kept.join("\n")
}
function forgetCodexTrust() {
  const config = join(codexHome, "config.toml")
  if (existsSync(config)) {
    const before = readFileSync(config, "utf8")
    const after = withoutTrust(before, workRoot)
    if (after !== before) writeFileSync(config, after)
  }
  for (const o of outposts) {
    if (!outpostToolHome) continue
    const path = `${outpostToolHome}/.codex/config.toml`
    const read = run("ssh", [o.ssh, `cat '${path}'`], process.env)
    const after = withoutTrust(read.stdout, `/tmp/attn-agent-bench/${stamp}`)
    if (read.status === 0 && after !== read.stdout) run("ssh", [o.ssh, `cat > '${path}'`], process.env, { stdin: after })
  }
}

const build = spawnSync("go", ["build", "-o", wsctlBinary, "./scripts/wsctl"], { cwd: product, encoding: "utf8" })
if (build.status !== 0) throw new Error(`go build ./scripts/wsctl: ${build.stderr}`)
const mermaidCheck = join(process.env.CARGO_TARGET_DIR ?? join(product, "native", "target"), "debug", "examples", "mermaid_check")
if (tasks.some((t) => t.mermaid)) {
  const built = spawnSync("cargo", ["build", "--example", "mermaid_check", "-p", "attn-app"], { cwd: join(product, "native"), encoding: "utf8", stdio: ["ignore", "inherit", "inherit"] })
  if (built.status !== 0) throw new Error("cargo build --example mermaid_check -p attn-app failed")
}
function drawsMermaid(source: string) {
  const r = run(mermaidCheck, [], process.env, { stdin: source })
  if (r.status === 2) return { drawn: false, skipped: [] }
  if (r.status !== 0 && r.status !== 1) throw new Error(`mermaid_check exited ${r.status}: ${r.stderr.trim()}`)
  return { drawn: true, skipped: r.stdout.split("\n").filter(Boolean) }
}
writeHomeWrappers()
const taskSettings = [...new Set(tasks.flatMap((t) => Object.keys(t.settings ?? {})))]
function cleanUp() {
  forgetCodexTrust()
  if (keep) return
  if (addedOutposts.length > 0) connectBeforeRemoving()
  for (const id of addedOutposts) {
    const r = run(wsctlBinary, ["outposts", "--remove", id], daemonEnv)
    if (r.status !== 0) console.error(`wsctl outposts --remove ${id}: ${r.stderr.trim()}`)
  }
  for (const o of outposts) run("ssh", [o.ssh, `rm -rf '/tmp/attn-agent-bench/${stamp}'`], process.env)
  spawnSync(attnBinary, ["instance", "clean", instance], { env: baseEnv(), stdio: "inherit" })
}
for (const signal of ["SIGINT", "SIGTERM"] as const)
  process.once(signal, async () => {
    if (!keep) await app?.stop()
    cleanUp()
    process.exit(130)
  })

const results: RunResult[] = []
try {
  if (rejudging.length > 0) await rejudgeAll()
  for (const codeMode of rejudging.length > 0 ? [] : [false, true]) {
    const group = cells.filter((c) => c.harness.codeMode === codeMode)
    if (group.length === 0) continue
    await startDaemon(codeMode)
    if (needsApp && !app) app = await App.start({ binaries, env: daemonEnv, appLocalDataDir: resolved.appLocalDataDir, log: join(out, "app.log") })
    for (const [index, task] of tasks.entries()) {
      for (const name of taskSettings) setting(name, task.settings?.[name] ?? "")
      for (const cell of (index % 2 ? [...group].reverse() : group).filter((c) => runsAt(task, c))) {
        harnessSettings(cell)
        const jobs = Array.from({ length: runsOf(task) }, (_, i) => i + 1)
        await Promise.all(
          Array.from({ length: task.restore || task.app ? 1 : Math.min(parallel, jobs.length) }, async () => {
            for (let n = jobs.shift(); n !== undefined; n = jobs.shift()) {
              let r = await runOnce(cell, task, n)
              if (r.fault === NEVER_REACHED) r = { ...(await runOnce(cell, task, n, true)), rerun: { why: r.why, cost: r.usage.cost } }
              results.push(r)
              console.error(`${r.pass ? "PASS" : "FAIL"} ${r.task} ${r.cell} #${r.n} models=${r.usage.models.join("+")} held=${r.toolsHeld} turns=${r.metrics.turns} tool=${r.metrics.toolCalls} cli=${r.metrics.cliCalls} in=${r.usage.input}+${r.usage.cacheRead}r+${r.usage.cacheWrite}w cost=$${r.usage.cost.toFixed(3)} ${Math.round(r.turnMs / 1000)}s ${r.pass ? "" : r.why}`)
            }
          }),
        )
      }
    }
  }
} finally {
  if (rejudging.length === 0) writeResults()
  if (!keep) await app?.stop()
  cleanUp()
  console.log(`runs: ${out}\nwork folders: ${workRoot}${keep ? `\ninstance ${instance} kept; clean it with: attn instance clean ${instance}` : ""}`)
}

function writeResults() {
  writeFileSync(join(out, "results.json"), JSON.stringify({ instance, cells: cells.map((c) => c.id), results }, null, 1))
  const report = `${table(results)}\n${cells.some((c) => c.harness.agent === "sigma") ? `\n${judgeD22(results)}\n` : ""}${results.some((r) => r.view) ? `\n${viewTables(results)}\n${pictures(results)}\n` : ""}${results.some((r) => r.unasked) ? `\n${noViewTable(results)}\n` : ""}`
  writeFileSync(join(out, "table.md"), report)
  console.log(report)
}
