import { GARDEN_LIFECYCLE_MOVES } from '../goValues.generated'
import type { SeedStatus, Verb } from './seed'

type Column = 'ready' | 'growing' | 'parked' | 'closed'

const columnOfStatus = (status: string): Column => {
  switch (status) {
    case 'harvested':
    case 'withered':
      return 'closed'
    case 'parked':
      return 'parked'
    case 'growing':
      return 'growing'
    default:
      return 'ready'
  }
}

const legalVerbs = (status: SeedStatus, target: Column): Verb[] =>
  GARDEN_LIFECYCLE_MOVES.filter(
    (move) =>
      !move.claims && columnOfStatus(move.to) === target && (move.from as readonly string[]).includes(status),
  ).map((move) => move.verb as Verb)

export const verbsFor = (seed: { readonly status: SeedStatus }): Verb[] =>
  (['growing', 'parked', 'closed', 'ready'] as const).flatMap((column) => legalVerbs(seed.status, column))
