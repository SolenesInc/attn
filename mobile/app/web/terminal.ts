import type { OpenTerminalOn, TerminalSink } from 'attn-phone-core/link'
import { activeTerminal, mountTerminal } from './terminal/terminal'
import { base64ToBytes, type FromPage, type ToPage } from '../src/terminal/bridge'

declare global {
  interface Window {
    readonly ReactNativeWebView: { readonly postMessage: (data: string) => void }
  }
}

const post = (message: FromPage) => window.ReactNativeWebView.postMessage(JSON.stringify(message))

let sink: TerminalSink | null = null
let scrollToBottom: string | null = null

const open: OpenTerminalOn = (request, opened) => {
  sink = opened
  post({ t: 'open', ...request })
  return {
    input: (data) => {
      post({ t: 'input', data })
      return true
    },
    grant: (bytes) => post({ t: 'grant', bytes }),
    resize: (next) => post({ t: 'resize', ...next }),
    close: () => {
      sink = null
    },
  }
}

const receive = (event: Event) => {
  const message = JSON.parse((event as MessageEvent<string>).data) as ToPage
  switch (message.t) {
    case 'screen':
      return sink?.screen(message.screen, base64ToBytes(message.screen.ansi))
    case 'output':
      return sink?.output(base64ToBytes(message.data))
    case 'resized':
      return sink?.resized(message.cols, message.rows)
    case 'ended':
      return sink?.ended()
    case 'failed':
      return sink?.failed(message.message)
    case 'key':
      return activeTerminal?.sendKey(message.key)
    case 'scrollToBottom':
      scrollToBottom = message.input
      return
  }
}

document.addEventListener('message', receive)
window.addEventListener('message', receive)

mountTerminal(
  document.getElementById('terminal')!,
  open,
  (text) => post({ t: 'status', text }),
  (near, named) => post({ t: 'tap', near, named }),
  (target, held, at) => post({ t: 'reference', target, held, at }),
  (url) => post({ t: 'link', url }),
  () => scrollToBottom,
)
