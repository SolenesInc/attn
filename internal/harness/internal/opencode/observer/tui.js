import { request } from "node:http"
import { createEffect } from "solid-js"

export default {
  id: "attn-view",
  setup(ctx) {
    const socketPath = process.env.ATTN_OPENCODE_VIEW
    if (!socketPath) return
    let latest
    let timer
    const send = (body) => {
      clearTimeout(timer)
      const report = request({ socketPath, path: "/route", method: "POST", headers: { "content-type": "application/json" } })
      report.on("response", (response) => response.resume())
      report.on("error", () => {
        if (body === latest) timer = setTimeout(() => send(body), 1000)
      })
      report.end(body)
    }
    createEffect(() => {
      latest = JSON.stringify(ctx.ui.router.current())
      send(latest)
    })
    return () => clearTimeout(timer)
  },
}
