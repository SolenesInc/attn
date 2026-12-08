import * as TurboModuleRegistry from 'react-native/Libraries/TurboModule/TurboModuleRegistry'

type Listener = (data: string) => void
type DirectMessage = {
  readonly messagingModuleName?: string
  readonly nativeEvent?: { readonly data?: string }
}
type DirectNavigation = {
  readonly lockIdentifier?: unknown
  readonly nativeEvent?: { readonly lockIdentifier?: unknown }
}
type Locks = { readonly shouldStartLoadWithLockIdentifier: (shouldStart: boolean, lock: number) => void }

type CallableModules = { readonly RN$registerCallableModule?: (name: string, factory: () => object) => void }

const listeners = new Map<string, Listener>()
let registered = false

export const deliverWebViewMessage = (name: unknown, data: unknown) => {
  if (typeof name === 'string' && typeof data === 'string') listeners.get(name)?.(data)
}

export const decideWebViewLoad = (allowed: boolean, lock: unknown) => {
  if (typeof lock === 'number')
    TurboModuleRegistry.get<Locks>('RNCWebViewModule')?.shouldStartLoadWithLockIdentifier(allowed, lock)
}

export const refuseAndroidNavigations = () => {
  if (registered) return
  registered = true
  ;(globalThis as CallableModules).RN$registerCallableModule?.('RNCWebViewMessagingModule', () => ({
    onMessage: (event: DirectMessage) =>
      deliverWebViewMessage(event.messagingModuleName, event.nativeEvent?.data),
    onShouldStartLoadWithRequest: (event: DirectNavigation) =>
      decideWebViewLoad(false, event.nativeEvent?.lockIdentifier ?? event.lockIdentifier),
  }))
}

export const listenToWebView = (name: string, listener: Listener) => {
  refuseAndroidNavigations()
  listeners.set(name, listener)
  return () => {
    if (listeners.get(name) === listener) listeners.delete(name)
  }
}

export const allowWebViewLoad = (payload: { readonly lockIdentifier?: unknown } | undefined) =>
  decideWebViewLoad(true, payload?.lockIdentifier)
