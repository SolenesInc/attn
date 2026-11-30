import '@effect/ui-native/networking'
import * as NativeApp from '@effect/ui-native/NativeApp'
import * as NativeRouter from '@effect/ui-native/NativeRouter'
import { Layer } from 'effect'
import { App } from './App'
import * as native from './native'
import { AppRoute } from './routes'

native.installArrayToSorted()
native.installWebCrypto(native.crypto())

NativeApp.register(
  NativeApp.mount(App, NativeRouter.props(AppRoute)).pipe(
    Layer.provide(NativeRouter.layer({ routes: AppRoute })),
  ),
)
