import '@effect/ui-native/networking'
import * as NativeApp from '@effect/ui-native/NativeApp'
import { App } from './App'
import * as native from './native'

native.installArrayToSorted()
native.installWebCrypto(native.crypto())

NativeApp.register(NativeApp.mount(App, {}))
