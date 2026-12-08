import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { mermaidScript } from './diagram/mermaid.generated'
import { galleryScript } from './gallery/page.generated'
import type { GalleryPicture } from './model'
import type { Palette } from './ui'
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

export const zoomPage = (svg: string, background: string) => page(svg, true, background)

export const galleryPage = (
  gallery: { readonly pictures: ReadonlyArray<GalleryPicture>; readonly at: number },
  palette: Palette,
) =>
  `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no"><style>
html,body{margin:0;height:100%;overflow:hidden;background:${palette.page};color:${palette.text};font:15px system-ui,-apple-system,sans-serif;-webkit-user-select:none;user-select:none}
body{display:flex;flex-direction:column}
#stage{flex:1;min-height:0;display:flex;gap:12px;padding:0 16px;touch-action:none}
#stage.stacked{flex-direction:column}
.pane{flex:1;min-width:0;min-height:0;display:flex;flex-direction:column}
.pane header{display:flex;gap:8px;justify-content:space-between;padding:6px 0}
.caption{font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.said{color:${palette.muted};white-space:nowrap;font-variant-numeric:tabular-nums}
.box{position:relative;flex:1;overflow:hidden;border-radius:8px;background:${palette.surface}}
.picture{position:absolute;transform-origin:center}
#bar{display:flex;flex-direction:column;gap:8px;padding:12px 16px}
.row{display:flex;gap:8px}
button{flex:1;min-height:44px;border:0;border-radius:8px;background:${palette.sunken};color:${palette.text};font:inherit;font-weight:600}
button[hidden]{display:none}
</style></head><body><main id="stage"></main><footer id="bar"><div class="row"><button id="back">‹ Frame</button><button id="play">Play</button><button id="forward">Frame ›</button><button id="speed">1x</button></div><div class="row"><button id="previous">‹ Picture</button><button id="two">Two together</button><button id="next">Picture ›</button></div></footer><script type="application/json" id="gallery">${JSON.stringify({ pictures: gallery.pictures, at: gallery.at }).replaceAll('<', '\\u003c')}</script><script>${escapedScript(galleryScript)}</script></body></html>`
