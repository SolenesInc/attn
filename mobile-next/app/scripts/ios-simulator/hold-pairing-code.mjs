import { readFileSync } from 'node:fs'
import { homedir } from 'node:os'

const [profile, url = 'ws://127.0.0.1:9849/ws'] = process.argv.slice(2)
if (!profile) {
  console.error('usage: node hold-pairing-code.mjs <profile id> [daemon ws url]')
  process.exit(64)
}
const tokenFile = process.env.ATTN_CLIENT_TOKEN_FILE ?? `${homedir()}/.attn/client-token`
const requestId = `ios-simulator-${Date.now()}`
const ws = new WebSocket(url)
ws.onopen = () =>
  ws.send(
    JSON.stringify({
      cmd: 'client_hello',
      client_kind: 'wsctl',
      version: 'ios-simulator-proof',
      capabilities: [],
      client_token: readFileSync(tokenFile, 'utf8').trim(),
    }),
  )
ws.onmessage = (event) => {
  const message = JSON.parse(String(event.data))
  if (message.event === 'initial_state') {
    ws.send(JSON.stringify({ cmd: 'phone_pair_begin', request_id: requestId, profile_id: profile }))
  } else if (message.event === 'command_error') {
    console.error(`command_error: ${message.error ?? JSON.stringify(message)}`)
  } else if (message.event === 'phone_pair_begin_result' && message.request_id === requestId) {
    if (!message.success) {
      console.error(`the home refused a pairing code: ${message.error}`)
      process.exit(1)
    }
    console.log(`QR ${message.pairing_code.qr}`)
    setTimeout(() => process.exit(0), Date.parse(message.pairing_code.expires_at) - Date.now())
  }
}
ws.onclose = (event) => {
  console.error(`the daemon closed the socket: ${event.code} ${event.reason}`)
  process.exit(2)
}
