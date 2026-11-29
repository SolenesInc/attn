import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { mermaidScript } from './diagram/mermaid.generated'
import { allowWebViewLoad, deliverWebViewMessage, listenToWebView } from './webViewMessages'

type WebViewMessage = { readonly data: string }

type WebViewEvents = Native.ViewEvents & { readonly message: WebViewMessage }

let count = 0

const listenOnce = (node: NativeNode, host: Native.ViewHost): string => {
  const name = `attn-html:${(count += 1)}`
  const target = new WeakRef(node)
  const stop = listenToWebView(name, (data) => {
    stop()
    const live = target.deref()
    if (live !== undefined) host.fire(live, 'message', { data })
  })
  return name
}

export const webView = Native.defineView(
  () =>
    new Native.Element<any, never, WebViewEvents, 'html-webview'>('html-webview').forward((node) =>
      'message' in node.handlers ? node.prop('answersOnce', true) : node,
    ),
  {
    viewName: 'RNCWebView',
    defaults: {
      javaScriptEnabled: true,
      originWhitelist: ['about:blank'],
      setBuiltInZoomControls: true,
      setDisplayZoomControls: false,
      showsHorizontalScrollIndicator: false,
      showsVerticalScrollIndicator: false,
    },
    props: {
      answersOnce: (node, value, host) => {
        host.set(node, 'messagingEnabled', value === true)
        if (value === true) host.set(node, 'messagingModuleName', listenOnce(node, host))
      },
      html: (node, value, host) => host.set(node, 'newSource', { html: value, baseUrl: 'about:blank' }),
    },
    events: {
      topMessage: (node, payload) => deliverWebViewMessage(node.props['messagingModuleName'], payload?.data),
      topShouldStartLoadWithRequest: (_, payload) => allowWebViewLoad(payload),
    },
  },
)

const escapedScript = (text: string) => text.replaceAll('</script', '<\\/script')

const mermaidTag = `<script>${escapedScript(mermaidScript)}</script>`

const page = (body: string, zoomable: boolean, background: string) =>
  `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, ${
    zoomable ? 'maximum-scale=8, user-scalable=yes' : 'user-scalable=no'
  }"><style>html,body{margin:0;padding:0;background:${background}}svg,img{display:block;width:100%!important;max-width:none!important;height:auto}</style></head><body>${body}</body></html>`

export const topToBottom = (code: string) => code.replace(/^(\s*(?:graph|flowchart)\s+)(?:LR|RL)\b/m, '$1TB')

export const rendererPage = (code: string, dark: boolean) =>
  page(
    `<script>
const post = (result) => window.ReactNativeWebView.postMessage(JSON.stringify(result))
window.onerror = (message) => post({ error: String(message) })
</script>${mermaidTag}<script>
mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme: ${JSON.stringify(dark ? 'dark' : 'neutral')} })
mermaid.render('diagram', ${escapedScript(JSON.stringify(topToBottom(code)))}).then(
  ({ svg }) => post({ svg }),
  (error) => post({ error: String(error?.message ?? error) }),
)
</script>`,
    false,
    'white',
  )

export type Rendered =
  { readonly svg: string; readonly width: number; readonly height: number } | { readonly error: string }

export const readRendered = (data: string): Rendered => {
  try {
    const result = JSON.parse(data) as Partial<{ svg: string; error: string }>
    if (typeof result.svg !== 'string') return { error: result.error ?? 'the renderer answered nothing' }
    const [, width = '0', height = '0'] = /viewBox="[\d.-]+ [\d.-]+ ([\d.]+) ([\d.]+)"/.exec(result.svg) ?? []
    return { svg: result.svg, width: Number(width), height: Number(height) }
  } catch {
    return { error: 'the renderer answered something that is not JSON' }
  }
}

export const diagramPage = (svg: string, background: string) => page(svg, false, background)

export const zoomPage = (
  content: { readonly svg: string } | { readonly url: string; readonly alt: string },
  background: string,
) =>
  page(
    'svg' in content
      ? content.svg
      : `<img src="${content.url}" alt="${content.alt.replaceAll('"', '&quot;')}">`,
    true,
    background,
  )
