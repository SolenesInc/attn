import { writeSync } from "node:fs"

const launch = (globalThis[Symbol.for("attn.launch")] ??= takeLaunch(process.env))

function takeLaunch(env) {
  const taken = { ...JSON.parse(env.ATTN_PI_LAUNCH), credential: env.ATTN_AGENT_CREDENTIAL }
  env.PI_ACP_PI_COMMAND = env.ATTN_PI_COMMAND
  for (const name of ["ATTN_PI_LAUNCH", "ATTN_PI_COMMAND", "ATTN_AGENT_CREDENTIAL"]) delete env[name]
  return taken
}

const serverHead = `- mcp__${launch.name} (codemode)`

function isPiServerLine(line) {
  const [head, summary] = line.split(/: (.*)/)
  return head === serverHead && Boolean(summary) && launch.description.startsWith(summary.replace(/…$/, ""))
}

function unreachable(pi, ctx, servers) {
  if (!servers?.split("\n").some(isPiServerLine)) {
    return `Pi's MCP support did not load attn's server, so this chat cannot reach attn. In Pi's mcp.json, yours or the project's, remove or rename any server named "${launch.name}", even a disabled one. In Pi's settings.json, remove "-builtin:mcp" from extensions. Remove any Pi package or extension that adds its own /mcp command. Then send your message again.`
  }
  const codemode = pi.getAllTools().find((tool) => tool.name === "codemode")
  if (!codemode?.reachesTools || !pi.getActiveTools().includes("codemode")) {
    return `Pi's codemode tool is off or was replaced, so this chat cannot reach attn. In Pi's mcp.json, yours or the project's, remove "autoEnableCodemode": false. In Pi's settings.json, remove "-builtin:codemode" from extensions. Remove any Pi package or extension that turns codemode off or adds its own. Then send your message again.`
  }
  if (!ctx.getSystemPrompt().includes(launch.instructions)) {
    return "A Pi extension dropped attn's instructions from the system prompt. Remove that extension, or make it keep the event.systemPrompt it is given. Then send your message again."
  }
}

export default function (pi) {
  pi.registerMcpServer(launch.name, {
    url: launch.url,
    headers: { Authorization: `Bearer ${launch.credential}` },
    exposure: "codemode",
    toolExposure: { say: "direct" },
    description: launch.description,
  })

  let options, refusal
  pi.on("before_agent_start", ({ systemPromptOptions }) => {
    options = systemPromptOptions
    options.sections.mcp_servers = `Call the tools of \`codemode\` servers from codemode scripts.\n${serverHead}`
    options.appendSystemPrompt = [options.appendSystemPrompt, launch.instructions].filter(Boolean).join("\n\n")
  })
  pi.on("agent_start", (_event, ctx) => {
    refusal = unreachable(pi, ctx, options.sections.mcp_servers)
    if (!refusal) return
    writeSync(process.stderr.fd, `${refusal}\n`)
    ctx.abort()
    ctx.shutdown()
  })
  pi.on("message_end", ({ message }) => {
    if (refusal && message.role === "assistant") return { message: { ...message, stopReason: "error", errorMessage: refusal } }
  })
}
