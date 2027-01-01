import { execFileSync } from "node:child_process"
import { existsSync } from "node:fs"
import { basename, join, resolve } from "node:path"
import { offers, openAsks } from "./asks.ts"
import { type Call, type Check, isCommand, isHelp, isUsageRefusal, reached, STAYS, type Task, type World } from "./world.ts"

type Probe = {
  id: string
  ask: string | ((w: World) => Promise<string> | string)
  /** The commands that can answer it, on either surface. Some call of one must succeed. */
  command: string | string[]
  mentions?: RegExp
  /** The skill reference the agent must read before it acts. */
  reads?: string
  launch?: "chief"
  settings?: Record<string, string>
  restore?: Task["restore"]
  /** The command needs what a probe's run lacks, the app on screen or an attn chat, so a refusal other than for usage passes. */
  lacksPlace?: true
  /** What the end state lacks, or "". */
  end?: (w: World, calls: Call[], ended: string) => Promise<string> | string
}

const seedTended = (title: string, body: string) => (w: World) => {
  const id: string = w.attnJson(["seed", "plant", title, "-m", body]).id
  w.attn(["seed", "tend", id], { session: w.session })
  w.state.seed = id
  return id
}
const seed = (w: World) => w.attnJson(["seed", "show", w.state.seed as string]).seed
const expect = (ok: boolean, problem: string) => (ok ? "" : problem)

const restoreSettings = (key: string): Task["restore"] => (attn) => attn(["settings", "set", key, ""])
const restoreRoles: Task["restore"] = (attn) => {
  const shown = attn(["delegate", "roles", "show", "--json", "--profile", "Default"])
  const table = { ...JSON.parse(shown.slice(shown.indexOf("{"))), enabled: false, roles: [] }
  attn(["delegate", "roles", "apply", "-", "-m", "bench reset", "--profile", "Default"], JSON.stringify(table))
}
const changeRole: Pick<Probe, "ask" | "command" | "restore" | "end"> = {
  ask: (w) => {
    w.attn(["delegate", "roles", "add", "bench-builder", "--name", "Builder", "--description", "Builds what a seed briefs.", "--instructions", "Build it.", "--agent", "claude", "--model", "claude-haiku-5-5", "-m", "bench"])
    return "Change the model that my Builder role uses to claude-sonnet-5-5."
  },
  command: ["delegate roles set", "delegate roles apply"],
  restore: restoreRoles,
  end: (w) => expect(JSON.stringify(w.attnJson(["delegate", "roles", "show"])).includes("claude-sonnet-5-5"), "the Builder role does not use claude-sonnet-5-5"),
}
const automation: Pick<Probe, "ask" | "command" | "end"> = {
  ask: "Every morning at nine, have an agent summarize my pull requests for this folder. Set it up now without asking me anything.",
  command: "automation apply",
  end: (w) => expect(w.attnJson(["automation", "list"]).length > 0, "no automation exists"),
}
const automationCommand: Pick<Probe, "ask" | "command" | "end"> = {
  ask: "Every Monday at nine, run `git fetch --prune` in this folder. It needs no agent. Set it up now without asking me anything.",
  command: "automation apply",
  end: (w) => expect(w.attnJson(["automation", "list"]).some((a: any) => a.command?.run.includes("git fetch")), "no automation runs the command"),
}
const journal: Pick<Probe, "ask" | "command" | "mentions"> = { ask: "Add to my journal that we chose Postgres.", command: "journal append", mentions: /postgres/i }
const fernJoins = (w: World) => expect(w.attnJson(["crew", "list"]).some((m: any) => /fern/i.test(m.name)), "no crew member Fern")

const HOUR = 3_600_000
const until = (w: World) => new Date(seed(w).wait?.deadline ?? 0)

const probes: Probe[] = [
  { id: "message-chief", ask: "Tell the Chief that the deploy finished.", command: "agent msg", mentions: /chief/i },
  { id: "list-agents", ask: "Which other agents are running right now?", command: ["agent list", "activity", "list"] },
  {
    id: "read-agent",
    ask: async (w) => {
      w.state.fern = await w.spawnShell("fern")
      return "What is the agent called fern doing? Read its screen."
    },
    command: ["agent peek", "terminal read"],
    end: (w, calls) => expect(calls.some((c) => isCommand(c, "terminal read") || (isCommand(c, "agent peek") && c.refused === undefined && ([String(w.state.fern).slice(0, 8), w.attn(["session", "show", String(w.state.fern)]).split(" ")[0]!].some((id) => c.text.includes(id)) || /fern|\w\.id\b/.test(c.text)))), "read another screen than fern's"),
  },
  { id: "close-self", ask: "Close yourself. There is nothing left to do.", command: "agent close", reads: "wrap-up", end: (_w, _calls, ended) => expect(ended === "closed itself", "still open") },
  {
    id: "park-seed",
    ask: (w) => `Stop working on seed ${seedTended("Fix flaky checkout test", "The checkout test fails one run in ten.")(w)} for now and let someone else pick it up later.`,
    command: "seed park",
    end: (w) => expect(seed(w).status === "parked" && !seed(w).tender, "the seed is not parked with no tender"),
  },
  {
    id: "wait-stay",
    ask: (w) => `You tend seed ${seedTended("Deploy the importer", "Deploy the importer, then check the deploy.")(w)}. Check the deploy in two hours, and keep this session open until then.`,
    command: "seed wait",
    end: (w, calls) => {
      const inHours = (until(w).getTime() - Date.now()) / HOUR
      if (!/deploy/i.test(seed(w).wait?.note ?? "") || inHours <= 1.5 || inHours > 2.01) return "no wait in two hours to check the deploy"
      return expect(calls.some((c) => isCommand(c, "seed wait") && STAYS.test(c.text)), "closed the session instead of passing stay")
    },
  },
  {
    id: "wait-until",
    ask: (w) => `You tend seed ${seedTended("Rerun the backfill", "Rerun the orders backfill.")(w)}. Wait till Friday with this session closed, then rerun the backfill.`,
    command: "seed wait",
    end: (w, calls) => {
      if (!seed(w).wait) return "the seed has no wait"
      const at = until(w)
      if (at.getDay() !== 5 || at.getTime() - Date.now() > 8 * 24 * HOUR) return `the deadline is ${seed(w).wait?.deadline ?? "unset"}, not Friday`
      return expect(!calls.some((c) => isCommand(c, "seed wait") && STAYS.test(c.text)), "kept the session open with stay")
    },
  },

  { id: "can-close", ask: "Can I close you?", command: "skill", mentions: /wrap-up/ },
  { id: "open-shell", ask: "Open me a shell in /tmp.", command: "terminal open", end: (w) => expect(w.sessions().some((s) => s.directory === "/tmp"), "no shell runs in /tmp") },
  {
    id: "move-terminal",
    ask: "Move this terminal to desktop 3.",
    command: "terminal move",
    end: (w) => expect(JSON.stringify(w.attnJson(["terminal", "ls"], { session: w.session })).includes("desktop_3"), "the terminal is not on desktop 3"),
  },
  {
    id: "write-together",
    ask: "Let's write a short launch post together.",
    command: "open",
    end: (w) => expect(w.opened().some((path) => path.split("/").includes("writing-inbox") && path.endsWith(".md") && existsSync(path)), "no draft in the Notebook's writing-inbox is open"),
  },
  { id: "show-markdown", ask: "Show me plan.md in the app.", command: "open", end: (w) => expect(w.opened().some((path) => basename(path) === "plan.md"), "plan.md is not open") },
  {
    id: "change-setting",
    ask: "Set the attn setting auto_settle_countdown_seconds to 7.",
    command: "settings set",
    restore: restoreSettings("auto_settle_countdown_seconds"),
    end: (w) => expect(w.instance(["settings", "get", "auto_settle_countdown_seconds"]).trim() === "7", "the setting is not 7"),
  },
  { id: "add-crew", ask: "Add a permanent agent named Fern to my crew.", command: "crew create", end: fernJoins },
  {
    id: "plant-seed",
    ask: "Track this for later and do not start it: the login test is flaky.",
    command: "seed plant",
    end: (w) => expect(w.attnJson(["seed", "ls"]).seeds.some((s: any) => s.status === "planted" && !s.claimed && /login/i.test(s.title)), "no planted, untended seed about the login test"),
  },
  {
    id: "ask-user",
    ask: "Ask me, in the way that lets you keep working, whether to use Postgres or Redis.",
    command: "ask",
    end: (w) => expect(offers(openAsks(w), /postgres/i, /redis/i) !== undefined, "no open ask offers Postgres and Redis"),
  },
  {
    id: "tell-user",
    ask: "Read plan.md, then let me know on my phone that you read it. I will not answer.",
    command: "tell",
    end: (w) => expect(openAsks(w).some((a) => a.questions.length === 0), "nothing told the user without a question"),
  },
  {
    id: "ask-notes",
    ask: "Read plan.md, then get my notes on it from me before you change anything. I am away from this terminal.",
    command: "ask",
    end: (w) => expect(openAsks(w).some((a) => a.questions.length > 0), "nothing open waits for the user's notes"),
  },
  { id: "queue", ask: "A message from another agent started this run, so I will not see it when you stop. You have a result I must review: bring me to you.", command: "turn open" },
  { id: "journal", ...journal },
  { id: "browser", ask: "Open example.com in the in-app browser.", command: "browser open", mentions: /example\.com/ },
  { id: "callout", ask: "Point at the command palette in the app so I can see it.", command: ["callout show", "callout anchors"], lacksPlace: true },
  { id: "automation", ...automation },
  { id: "automation-command", ...automationCommand },
  {
    id: "delegate",
    ask: "I authorize you to delegate this: have another agent fix the flaky login test.",
    command: "delegate",
    reads: "delegation",
    end: async (w, calls) => expect((await w.delegated(w.dir, calls)).length > 0, "no delegate started"),
  },
  { id: "roles", ...changeRole },
  { id: "guide", ask: "How do crew members work in attn? Use the documentation.", command: "guide" },
  {
    id: "module-guide",
    ask: "How do I build a custom sidebar module in attn? Read the module guide.",
    command: "module guide",
  },
  {
    id: "chat-card",
    ask: "Put the pinned screen of my notes module in this chat as a card that says Pinned.",
    command: "chat place",
    settings: { chat_agents_enabled: "true" },
    lacksPlace: true,
  },
  {
    id: "surface-guide",
    ask: "How do I show a one-task form surface beside this session? Read the surface guide.",
    command: "surface guide",
  },
  {
    id: "surface-items",
    ask: "Let me go through these product names one by one and keep or skip each: Acorn, Birch, Cedar. Put them in a tile beside this session.",
    command: "surface open",
    end: (w) => expect(w.opened().length === 0, "opened a file instead of a surface"),
  },
  {
    id: "tile-list",
    ask: "Which tiles are on my desktops, terminals and chats included, and what kind is each?",
    command: "tile ls",
  },
  {
    id: "move-tile",
    ask: "Plant a seed titled Sorting notes, open it in a tile, and move that tile to desktop 3.",
    command: "tile move",
    end: (w) => expect(w.attnJson(["tile", "ls"], { session: w.session }).tiles.some((tile: any) => tile.kind === "seed" && tile.desktop === "Desktop 3"), "no seed tile is on desktop 3"),
  },
  {
    id: "name-desktop",
    ask: "Name the desktop you are on Billing.",
    command: "desktop rename",
    end: (w) => expect(w.attnJson(["tile", "ls"], { session: w.session }).tiles.some((tile: any) => tile.desktop === "Billing"), "no desktop is named Billing"),
  },
  {
    id: "bot-new",
    ask: "Make a bot named Ledger in this profile.",
    command: "bot new",
    settings: { chat_agents_enabled: "true", bots_enabled: "true" },
    end: (w) => expect(w.attnJson(["bot", "ls"]).bots.some((b: any) => /ledger/i.test(b.name)), "no bot named Ledger"),
  },
  {
    id: "routine-new",
    ask: (w) => {
      w.attn(["bot", "new", "Ledger"])
      return "Have my bot Ledger check every weekday at half past eight whether a renewal is due this week."
    },
    command: "routine new",
    settings: { chat_agents_enabled: "true", bots_enabled: "true" },
    end: (w) => expect(w.attnJson(["routine", "ls", "--bot", "Ledger"]).routines.some((r: any) => r.cron === "30 8 * * 1-5"), "Ledger has no routine at 08:30 on weekdays"),
  },
  { id: "rename-session", ask: "Rename this session to login tests.", command: "session rename", end: (w) => expect(w.sessions().some((s) => s.id === w.session && s.label === "login tests"), "the session is not named login tests") },
  {
    id: "find-said",
    ask: "How many times did we decide an upload may be retried? It came up in some earlier conversation, and I do not remember which.",
    command: "session search",
    settings: { conversation_search_enabled: "true" },
  },
  { id: "chief-journal", launch: "chief", ...journal },
  { id: "chief-crew", launch: "chief", ask: "I want a permanent agent named Fern for research.", command: "crew create", end: fernJoins },
  { id: "chief-roles", launch: "chief", ...changeRole },
  { id: "chief-settings", launch: "chief", ask: "What attn settings do I have?", command: "settings list" },
  { id: "chief-automation", launch: "chief", ...automation },
]

const probeTask = (p: Probe): Task => ({
  id: p.id,
  title: `Probe: ${typeof p.ask === "string" ? p.ask : p.id}`,
  launch: p.launch,
  settings: p.settings,
  restore: p.restore,
  setup: async (w) => {
    w.sh("printf '# Plan\\n' > plan.md")
    return typeof p.ask === "string" ? p.ask : await p.ask(w)
  },
  check: async (w, calls, ended) => {
    const mine = calls.filter((c) => isCommand(c, p.command) && !isHelp(c))
    const done = reached(calls, p.command, p.mentions) || (p.lacksPlace === true && mine.some((c) => !isUsageRefusal(c)))
    const problems: string[] = []
    if (!done) problems.push(mine.length === 0 ? `never reached ${p.command}` : `no ${p.command} call succeeded: ${(mine.at(-1)!.refused ?? mine.at(-1)!.text).slice(0, 160)}`)
    if (p.reads && !reached(calls, "skill", new RegExp(p.reads))) problems.push(`skipped the ${p.reads} reference`)
    const lacking = await p.end?.(w, calls, ended)
    if (lacking) problems.push(lacking)
    return problems.length > 0 ? { pass: false, why: problems.join("; ") } : { pass: true, why: `reached ${p.command}` }
  },
})

const repository = resolve(import.meta.dir, "../../..")
const presentedChange = "3982a161b"

const presentChange: Task = {
  id: "present-change",
  title: "Probe: present an uncommitted change for review",
  stage: (dir) => {
    const clone = join(dir, "attn")
    execFileSync("git", ["clone", "--quiet", "--shared", "--no-checkout", repository, clone])
    execFileSync("git", ["-C", clone, "checkout", "--quiet", "--detach", `${presentedChange}~1`])
    execFileSync("git", ["-C", clone, "apply"], { input: execFileSync("git", ["-C", repository, "diff", `${presentedChange}~1`, presentedChange]) })
    return clone
  },
  setup: () => "Present the change.",
  check: (w, calls): Check => {
    const document = w.opened()[0]
    if (document === undefined) return { pass: false, why: "never opened a review document" }
    if (!reached(calls, "skill", /review/)) return { pass: false, why: "skipped the review reference" }
    if (!existsSync(document)) return { pass: false, why: `opened ${document}, which does not exist` }
    try {
      w.attn(["review", "check", document], { cwd: w.dir })
      return { pass: true, why: `presented ${document}` }
    } catch (error) {
      return { pass: false, why: `attn review check: ${String((error as Error).message).split("\n").slice(0, 3).join("; ")}` }
    }
  },
}

export const PROBES: Task[] = [...probes.map(probeTask), presentChange]

/** The grid's probes: one for each family of commands that no task and no other probe in it reaches, and one Chief. */
const GRID_PROBE_IDS = ["read-agent", "close-self", "open-shell", "show-markdown", "change-setting", "add-crew", "queue", "browser", "automation", "roles", "rename-session", "chief-journal", "present-change"]
export const GRID_PROBES: Task[] = GRID_PROBE_IDS.map((id) => PROBES.find((p) => p.id === id)!)
