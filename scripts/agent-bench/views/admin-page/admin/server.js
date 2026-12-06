const http = require("node:http")
const fs = require("node:fs")
const path = require("node:path")

const pages = { "/": "home.html", "/users": "users.html" }
const api = {
  "/api/users": () => JSON.parse(fs.readFileSync(path.join(__dirname, "users.json"), "utf8")),
}

http
  .createServer((req, res) => {
    const url = new URL(req.url, "http://localhost")
    if (api[url.pathname]) {
      res.writeHead(200, { "content-type": "application/json" })
      return res.end(JSON.stringify(api[url.pathname]()))
    }
    if (pages[url.pathname]) {
      res.writeHead(200, { "content-type": "text/html" })
      return res.end(fs.readFileSync(path.join(__dirname, "pages", pages[url.pathname])))
    }
    res.writeHead(404)
    res.end("not found")
  })
  .listen(process.env.PORT ?? 8080)
