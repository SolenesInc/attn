import { expect, test } from 'vitest'
import { chatIcons } from '../src/chatIcons.generated'
import { roleIcons } from '../src/roleIcons.generated'
import { chatIconSources, macRoleIconSources } from './icons'

test.each([
  ['the Mac role icons', roleIcons, macRoleIconSources()],
  ['its chat icons', chatIcons, chatIconSources()],
])('the phone draws %s; regenerate with `pnpm run icons` on a Mac', (_, icons, sources) => {
  const drawn = Object.fromEntries(Object.entries(icons).map(([name, icon]) => [name, icon.source]))
  expect(drawn).toEqual(sources)
})
