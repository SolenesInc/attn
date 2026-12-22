import { Inflate } from 'fflate'
import type { CourierFrame } from '../homeGateway/decode'

const inflateStream = () => {
  let load = new Uint8Array(0)
  const stream = new Inflate((bytes) => {
    load = bytes
  })
  return (deflated: Uint8Array): Uint8Array => {
    stream.push(deflated)
    return load
  }
}

export type Courier = ReturnType<typeof newCourier>

export const newCourier = () => {
  const id = crypto.randomUUID()
  let applied: number | undefined
  let askedAgain = false
  let inflate = inflateStream()
  return {
    id,
    applied: () => applied,
    reconnected: () => {
      askedAgain = false
    },
    receive: (
      { n, fresh, load }: CourierFrame,
      apply: (load: unknown) => void,
    ): 'applied' | 'skipped' | 'missed one' => {
      if (!fresh) {
        if (applied === undefined || n <= applied) return 'skipped'
        if (n > applied + 1) {
          if (askedAgain) return 'skipped'
          askedAgain = true
          return 'missed one'
        }
      } else inflate = inflateStream()
      apply(JSON.parse(new TextDecoder().decode(inflate(load))))
      applied = n
      askedAgain = false
      return 'applied'
    },
  }
}
