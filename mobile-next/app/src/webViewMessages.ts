import * as TurboModuleRegistry from 'react-native/Libraries/TurboModule/TurboModuleRegistry'

type Listener = (data: string) => void
type DirectMessage = {
  readonly messagingModuleName?: string
  readonly nativeEvent?: { readonly data?: string }
}
type Locks = { readonly shouldStartLoadWithLockIdentifier: (shouldStart: boolean, lock: number) => void }

type CallableModules = { readonly RN$registerCallableModule?: (name: string, factory: () => object) => void }

const listeners = new Map<string, Listener>()
let registered = false

export const deliverWebViewMessage = (name: unknown, data: unknown) => {
  if (typeof name === 'string' && typeof data === 'string') listeners.get(name)?.(data)
}

export const listenToWebView = (name: string, listener: Listener) => {
  if (!registered) {
    registered = true
    ;(globalThis as CallableModules).RN$registerCallableModule?.('RNCWebViewMessagingModule', () => ({
      onMessage: (event: DirectMessage) =>
        deliverWebViewMessage(event.messagingModuleName, event.nativeEvent?.data),
      onShouldStartLoadWithRequest: (event: { readonly lockIdentifier: number }) =>
        TurboModuleRegistry.get<Locks>('RNCWebViewModule')?.shouldStartLoadWithLockIdentifier(
          false,
          event.lockIdentifier,
        ),
    }))
  }
  listeners.set(name, listener)
  return () => {
    if (listeners.get(name) === listener) listeners.delete(name)
  }
}

export const allowWebViewLoad = (payload: { readonly lockIdentifier?: unknown } | undefined) => {
  if (typeof payload?.lockIdentifier === 'number')
    TurboModuleRegistry.get<Locks>('RNCWebViewModule')?.shouldStartLoadWithLockIdentifier(
      true,
      payload.lockIdentifier,
    )
}
