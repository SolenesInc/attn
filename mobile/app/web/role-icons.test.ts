import { expect, test } from 'vitest'
import { roleIcons } from '../src/roleIcons.generated'
import { macRoleIconSources } from './role-icons'

test('the phone draws the Mac role icons; regenerate with `pnpm run role-icons` on a Mac', () => {
  const drawn = Object.fromEntries(Object.entries(roleIcons).map(([name, icon]) => [name, icon.source]))
  expect(drawn).toEqual(macRoleIconSources())
})
