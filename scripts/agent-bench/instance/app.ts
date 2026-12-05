import { type ChildProcess, spawn, spawnSync } from "node:child_process"
import { constants, copyFileSync, openSync, readFileSync } from "node:fs"
import { createConnection } from "node:net"
import { join } from "node:path"

/** Tripwires. The app's automation server answered within 3 s of launch on ai-sandbox, and `make build-app` for a new
 * instance took 2m41s with sccache warm. */
const LAUNCH_MS = 60_000
const BUILD_MS = 30 * 60_000
const POLL_MS = 250
/** Wide enough for a session and a view side by side at the width a laptop gives each. */
const WINDOW = { x: 0, y: 0, width: 2400, height: 1350 }
/** A picture counts as changed past this many differing pixels. Two pictures of a tile at rest differ by none; the
 * smallest real change measured, a heading's number going from 42 to 97, changed 123. */
const MOVED_PIXELS = 50

/** How long a step lets the tile draw what it answered before the next. */
const STEP_MS = 150
/** Tripwire: the notice goes on the next frame after its button is pressed. */
const START_MS = 5_000
/** Tripwire: the app quits within a second of SIGTERM. */
const STOP_MS = 10_000

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** Whether two pictures of a tile differ by more than a tile at rest ever does. */
export function differs(before: string, after: string) {
  const diff = spawnSync("compare", ["-metric", "AE", before, after, "null:"], { encoding: "utf8" })
  return Number.parseFloat(diff.stderr) > MOVED_PIXELS
}
async function stopped(child: ChildProcess) {
  const exited = child.exitCode !== null || child.signalCode !== null ? Promise.resolve() : new Promise((r) => child.once("exit", r))
  child.kill("SIGTERM")
  await Promise.race([exited, wait(STOP_MS)])
}
type Tile = { tile_id?: string; tile_params?: string; children?: Tile[] }
export type Node = { key?: string; role?: string; name?: string; bounds?: [number, number, number, number]; children?: Node[] }

function* nodes<T extends { children?: T[] }>(node: T): Generator<T> {
  yield node
  for (const child of node.children ?? []) yield* nodes(child)
}

/** The instance's app, built for it and run under an X server of its own, driven only through its automation server,
 * so it takes no focus on any screen. Linux only, as the plot's D2 says. */
export class App {
  private constructor(
    private readonly manifest: string,
    private readonly display: ChildProcess,
    private readonly app: ChildProcess,
  ) {}

  /** Builds the app for `instance`, which claims the instance's port, so it runs before the daemon starts. The app goes
   * beside the bench's `attnd`, so it reuses the daemon the bench started. */
  static build(o: { repository: string; instance: string; binaries: string; env: NodeJS.ProcessEnv; appName: string; log: string }) {
    if (process.platform !== "linux") throw new Error("the view tasks run the app under Xvfb, so they run on Linux only")
    const built = spawnSync("make", ["build-app", `INSTANCE=${o.instance}`], { cwd: o.repository, env: o.env, stdio: ["ignore", openSync(o.log, "a"), openSync(o.log, "a")], timeout: BUILD_MS })
    if (built.status !== 0) throw new Error(`make build-app INSTANCE=${o.instance} failed; its output is in ${o.log}`)
    copyFileSync(join(o.repository, "native/target/staged/linux-tree", o.appName, "bin/attn-app"), join(o.binaries, "attn-app"), constants.COPYFILE_FICLONE)
  }

  /** Starts the built app on a new X display, with the daemon's environment. A start that fails stops both processes. */
  static async start(o: { binaries: string; env: NodeJS.ProcessEnv; appLocalDataDir: string; log: string }) {
    const display = spawn("Xvfb", ["-displayfd", "3", "-noreset", "-screen", "0", "2560x1440x24"], { stdio: ["ignore", "ignore", "ignore", "pipe"] })
    let child: ChildProcess | undefined
    try {
      const number = await new Promise<string>((resolve, reject) => {
        display.once("error", reject)
        display.once("exit", (code) => reject(new Error(`Xvfb exited with ${code} before it named a display`)))
        display.stdio[3]!.once("data", (chunk) => resolve(String(chunk).trim()))
      })
      const env = Object.fromEntries(Object.entries(o.env).filter(([k]) => !["WAYLAND_DISPLAY", "XDG_SESSION_TYPE", "HYPRLAND_INSTANCE_SIGNATURE"].includes(k)))
      const out = openSync(o.log, "a")
      child = spawn(join(o.binaries, "attn-app"), [], {
        env: { ...env, DISPLAY: `:${number}`, DBUS_SESSION_BUS_ADDRESS: "unix:path=/dev/null", AT_SPI_BUS_ADDRESS: "unix:path=/dev/null", ATTN_HARNESS_PARK_VISIBLE_PX: "0" },
        stdio: ["ignore", out, out],
      })
      const it = new App(join(o.appLocalDataDir, "debug", "ui-automation.json"), display, child)
      await it.ready()
      await it.request("set_window_bounds", { logicalBounds: WINDOW })
      return it
    } catch (error) {
      if (child) await stopped(child)
      display.kill("SIGTERM")
      throw error
    }
  }

  private async ready() {
    const deadline = Date.now() + LAUNCH_MS
    for (let last = ""; ; await wait(POLL_MS)) {
      if (this.app.exitCode !== null) throw new Error(`the app exited with ${this.app.exitCode} before its automation server answered`)
      if (Date.now() > deadline) throw new Error(`the app's automation server never answered: ${last}`)
      try {
        const m = JSON.parse(readFileSync(this.manifest, "utf8"))
        if (m.pid === this.app.pid && (await this.request("ping")).frontendReady) return
      } catch (error) {
        last = (error as Error).message
      }
    }
  }

  request(action: string, payload: object = {}): Promise<any> {
    const { port, token } = JSON.parse(readFileSync(this.manifest, "utf8"))
    return new Promise((resolve, reject) => {
      const socket = createConnection({ host: "127.0.0.1", port })
      let buffer = ""
      socket.on("connect", () => socket.write(JSON.stringify({ id: crypto.randomUUID(), token, action, payload }) + "\n"))
      socket.on("data", (chunk) => {
        buffer += chunk
        const end = buffer.indexOf("\n")
        if (end < 0) return
        socket.destroy()
        const reply = JSON.parse(buffer.slice(0, end))
        if (reply.ok) resolve(reply.result)
        else reject(new Error(`app ${action}: ${reply.error}`))
      })
      socket.on("error", reject)
    })
  }

  /** Shows `profile` on its first desktop, where the bench then places the run's session, as a person does who
   * switches to the profile before starting an agent. */
  async show(profile: string) {
    await this.request("run", { name: "profile.switch" })
    await this.request("press", { target: { key: `profile-switcher.choose.${profile}` } })
    await this.request("state", { of: "profiles", expect: { selected: profile } })
    await this.request("run", { name: "desktop.select1" })
    await this.request("state", { of: "window", expect: { current_desktop: `${profile}/desktop_1` } })
    await this.request("key", { chord: "Escape" })
  }

  /** The tile that shows a view file (`path`) or a kept view (`view`), and its desktop. */
  async tileOf(want: { path?: string; view?: string }) {
    const desktops: { id: string; tree_json?: string }[] = await this.request("state", { of: "desktops" })
    for (const d of desktops) {
      if (!d.tree_json) continue
      for (const t of nodes<Tile>(JSON.parse(d.tree_json))) {
        if (!t.tile_id || !t.tile_params) continue
        const params = t.tile_params.startsWith("{") ? JSON.parse(t.tile_params) : { path: t.tile_params }
        if ((want.path && params.path === want.path) || (want.view && params.view === want.view)) return { tile: t.tile_id, desktop: d.id }
      }
    }
    return undefined
  }

  /** The tile on screen, as a person brings it: Home for a tile on Home, else its desktop, then its entry on the shelf
   * when it sits there. A tile that is switched in appears a frame or more later, so it waits for the tile itself. */
  private async onScreen(at: { tile: string; desktop: string }): Promise<[number, number, number, number]> {
    const shown = await this.bounds(at.tile)
    if (shown) return shown
    const desktops: { id: string; kind: string }[] = await this.request("state", { of: "desktops" })
    const window = await this.request("state", { of: "window" })
    const home = desktops.find((d) => d.id === at.desktop)?.kind === "home"
    if (home ? window.view !== "Home" : window.current_desktop !== at.desktop) await this.request("press", { target: { key: `sidebar.desktop.${at.desktop}` } })
    const tree: Node = await this.request("tree")
    const shelved = [...nodes(tree)].some((n) => n.key === `shelf.entry.${at.tile}`)
    if (shelved) await this.request("press", { target: { key: `shelf.entry.${at.tile}` } })
    await this.request("wait", { target: { key: `tile.${at.tile}` } })
    const found = await this.bounds(at.tile)
    if (!found) throw new Error(`the tile ${at.tile} is not on screen`)
    return found
  }

  /** The tile's part of the window's accessibility tree, as the automation server reads it. */
  async tree(at: { tile: string; desktop: string }): Promise<Node> {
    await this.onScreen(at)
    const tree: Node = await this.request("tree")
    for (const n of nodes(tree)) if (n.key === `tile.${at.tile}`) return n
    throw new Error(`the tile ${at.tile} is not in the accessibility tree`)
  }

  private async bounds(tile: string) {
    const tree: Node = await this.request("tree")
    for (const n of nodes(tree)) if (n.key === `tile.${tile}` && n.bounds) return n.bounds
    return undefined
  }

  /** A picture of the tile alone: the automation server's `shot` of the window, cut to the tile's rectangle. */
  async picture(at: { tile: string; desktop: string }, file: string) {
    const [x, y, w, h] = await this.onScreen(at)
    const whole = `${file}.window.png`
    await this.request("shot", { path: whole })
    const cut = spawnSync("convert", [whole, "-crop", `${w}x${h}+${x}+${y}`, "+repage", file], { encoding: "utf8" })
    if (cut.status !== 0) throw new Error(`convert: ${cut.stderr}`)
    return file
  }

  /** Presses the notice's button that starts the view's commands, as the user does once, and waits for the notice to go. */
  async start(at: { tile: string; desktop: string }) {
    await this.onScreen(at)
    const notice = `tile.${at.tile}.view.start`
    await this.request("press", { target: { key: `${notice}.run` } })
    for (const deadline = Date.now() + START_MS; Date.now() < deadline; await wait(POLL_MS)) {
      const tree: Node = await this.request("tree")
      if (![...nodes(tree)].some((n) => n.key === notice)) return
    }
    throw new Error(`the view's start notice stayed ${START_MS / 1000}s after its button was pressed`)
  }

  /** Presses a point of the tile given as fractions of its box, which also gives the tile the keyboard. */
  async press(at: { tile: string; desktop: string }, point: [number, number]) {
    await this.onScreen(at)
    await this.request("press", { target: { key: `tile.${at.tile}` }, at: point })
    await wait(STEP_MS)
  }

  /** Plays the keys a game takes: Enter, the arrows and Space. */
  async keys(at: { tile: string; desktop: string }) {
    await this.onScreen(at)
    for (const chord of ["Enter", "Right", "Right", "Up", "Space", "Left", "Down"]) {
      await this.request("key", { chord })
      await wait(STEP_MS)
    }
  }

  /** Drags inside the tile from a point given as fractions of its box, by an offset in points. */
  async drag(at: { tile: string; desktop: string }, from: [number, number], by: [number, number]) {
    await this.onScreen(at)
    await this.request("drag", { target: { key: `tile.${at.tile}` }, at: from, by })
    await wait(STEP_MS)
  }

  /** Moves the pointer to a point of the tile given as fractions of its box. */
  async hover(at: { tile: string; desktop: string }, to: [number, number]) {
    await this.onScreen(at)
    await this.request("hover", { target: { key: `tile.${at.tile}` }, at: to })
    await wait(STEP_MS)
  }

  /** The tile's size in points. */
  async size(at: { tile: string; desktop: string }): Promise<[number, number]> {
    const [, , w, h] = await this.onScreen(at)
    return [w, h]
  }

  /** The app's CPU over `ms`, in cores, from /proc. */
  async cores(ms: number) {
    const used = () => {
      const fields = readFileSync(`/proc/${this.app.pid}/stat`, "utf8").split(") ")[1]!.split(" ")
      return Number(fields[11]) + Number(fields[12])
    }
    const ticks = Number(spawnSync("getconf", ["CLK_TCK"], { encoding: "utf8" }).stdout.trim()) || 100
    const before = used()
    await wait(ms)
    return (used() - before) / ticks / (ms / 1000)
  }

  /** Stops the app, then its X server, each by the process the bench started, and waits until the app has exited and
   * been reaped, since `attn instance clean` refuses an instance whose app still runs. */
  async stop() {
    await stopped(this.app)
    this.display.kill("SIGTERM")
  }
}
