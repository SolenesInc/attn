import * as Native from '@effect/ui-native/Native'
import type { NativeNode } from '@effect/ui-native/NativeHost'
import { decideWebViewLoad, refuseAndroidNavigations } from './webViewMessages'

export type ArtifactPage = { readonly html: string; readonly baseUrl: string }

type Failure = { readonly description?: string; readonly code?: number; readonly didCrash?: boolean }

type ArtifactViewEvents = Native.ViewEvents & {
  readonly loadingError: Failure
  readonly renderProcessGone: Failure
  readonly contentProcessDidTerminate: Failure
}

const withoutFragment = (url: string) => url.split('#')[0]

const loaded = new WeakSet<NativeNode>()

const iosLoadAllowed = (node: NativeNode, payload: Record<string, unknown> | undefined) => {
  const url = String(payload?.['url'] ?? '')
  if (payload?.['isTopFrame'] === false) return /^(about|data|blob):/.test(url)
  const page = node.props['newSource'] as ArtifactPage | undefined
  if (page === undefined || withoutFragment(url) !== withoutFragment(page.baseUrl)) return false
  if (url.includes('#')) return payload?.['navigationType'] !== 'reload'
  if (loaded.has(node)) return false
  loaded.add(node)
  return true
}

export const artifactWebView = Native.defineView(
  () => new Native.Element<any, never, ArtifactViewEvents, 'artifact-webview'>('artifact-webview'),
  {
    viewName: 'RNCWebView',
    defaults: {
      javaScriptEnabled: true,
      domStorageEnabled: true,
      setSupportMultipleWindows: false,
      javaScriptCanOpenWindowsAutomatically: false,
      setBuiltInZoomControls: true,
      setDisplayZoomControls: false,
    },
    props: {
      page: (node, value, host) => {
        refuseAndroidNavigations()
        loaded.delete(node)
        host.set(node, 'newSource', value)
      },
    },
    events: {
      topShouldStartLoadWithRequest: (node, payload) =>
        decideWebViewLoad(iosLoadAllowed(node, payload), payload?.lockIdentifier),
    },
  },
)
