const [extension] = process.argv.slice(1)
const servers = []
const handlers = {}
const { default: load } = await import(extension)
load({
  registerMcpServer: (name, { url, headers, exposure, description }) =>
    servers.push({ name, url, authorization: headers.Authorization, exposure, description }),
  on: (event, handler) => (handlers[event] = handler),
  getAllTools: () => [{ name: "codemode", reachesTools: "all" }],
  getActiveTools: () => ["read", "bash", "edit", "write", "codemode"],
})

const options = { appendSystemPrompt: "USER_APPEND_SYSTEM", sections: {} }
handlers.before_agent_start({ systemPromptOptions: options })
const forcedPrompt = [options.appendSystemPrompt, ...Object.values(options.sections), "USER_EXTENSION_SUFFIX"].join("\n")
const listed = servers.every((s) => forcedPrompt.includes(`- mcp__${s.name} (${s.exposure})`))
options.sections.mcp_servers = servers.map((s) => `- mcp__${s.name} (${s.exposure}): ${s.description}`).join("\n")
let refused = false
handlers.agent_start({}, { getSystemPrompt: () => forcedPrompt, abort: () => (refused = true), shutdown: () => {} })

const leaked = Object.keys(process.env).filter((name) => /^ATTN_(PI_|AGENT_CREDENTIAL)/.test(name) && !name.endsWith("_EXECUTABLE"))
if (refused || !listed || leaked.length) {
  console.error(`refused: ${refused}, servers in a prompt the user's extension fixed: ${listed}, left in the environment: ${leaked}`)
  process.exit(1)
}
console.log(JSON.stringify({ servers, instructions: options.appendSystemPrompt }))
