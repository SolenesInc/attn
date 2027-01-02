import * as NativeRouter from '@effect/ui-native/NativeRouter'
import { AppRoute, isSameScreen } from './routes'

export type Columns = { readonly list: number }

const leastWidth = 700

export const columnsIn = (width: number): Columns | null =>
  width < leastWidth ? null : { list: Math.round(Math.min(380, Math.max(300, width * 0.34))) }

type Followed = {
  readonly stack: NativeRouter.Stack<AppRoute>
  readonly left: NativeRouter.Stack<AppRoute>
}

const seeksAsk = (route: AppRoute) => route._tag === 'Session' && route.search.ask !== undefined
const seeksCall = (route: AppRoute) => route._tag === 'Session' && route.search.call !== undefined

const followScreens = (
  stack: NativeRouter.Stack<AppRoute>,
  navigation: NativeRouter.Navigation<AppRoute>,
) => {
  const replaced = stack[navigation.index]
  const returns =
    replaced !== undefined &&
    navigation.index < stack.length - 1 &&
    AppRoute.print(replaced.route) === AppRoute.print(navigation.route)
  const stays =
    replaced !== undefined &&
    isSameScreen(replaced.route, navigation.route) &&
    (returns || !(seeksAsk(navigation.route) || seeksCall(navigation.route)))
  return NativeRouter.follow(AppRoute, stays ? stack : stack.slice(0, navigation.index), navigation)
}

export const followKept = (
  { stack, left }: Followed,
  navigation: NativeRouter.Navigation<AppRoute>,
  keeps: boolean,
): Followed => {
  const next = followScreens(stack, navigation)
  if (!keeps) return { stack: next, left: [] }
  const gone = stack.filter(({ id }) => !next.some((entry) => entry.id === id))
  const top = next.at(-1)!
  const known = [...gone, ...left].filter(
    ({ route }) => !(seeksAsk(top.route) && isSameScreen(route, top.route)),
  )
  const same = stack.some(({ id }) => id === top.id)
    ? undefined
    : known.find(({ route }) => AppRoute.print(route) === AppRoute.print(top.route))
  return {
    stack: same === undefined ? next : [...next.slice(0, -1), { ...top, id: same.id }],
    left: known.filter(({ id }) => id !== same?.id).slice(0, 8),
  }
}
