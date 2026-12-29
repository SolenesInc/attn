# The phone reads the garden page by page

`read.seeds` lets a module's screen read the seeds that come after one it has. On the phone that field got lost, without an
error: the second page was the first one again.

```
screen: read.seeds({ first = 100, after = "s-9" })
  attn-tile-mobile   dropped after    now passes it on
  the phone app      no such field    now has it
  Home Gateway       no such field    garden_search takes after
  the home           ready since f158f9b1b2
```

Nobody has seen this fail: the only screen that reads by pages is a bot's Workers tab, and the phone does not show it yet.
It comes with Home Gateway version 53, so this change raises no version.

The mobile runtime now names every field of an ask, so the next new field cannot get lost there: it would not compile.

## Proof

- `TestAPhoneReadsTheGardenPageByPage`: a paired phone reads three seeds in three pages. It fails without the line in the home.
- `a_card_reads_the_garden_through_the_phone_app_and_again_once_seeds_change`: a screen's `after` reaches the phone app.
- `Cards.play.test.ts`: the phone app sends it to the home.

Fixes bug aad4079, which the review of main found. Seed: s-38ymnz
