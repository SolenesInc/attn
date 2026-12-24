# A module's list shows again that it has the keyboard, and an agent's press out of view leaves your card open

Two fixes to 90b5902228, the commit that let a module's agent rows open attn's own agent card. Both need `modules_enabled`, which is off by default.

## The keyboard in a module's list

A module draws its own rows. When they ignore the cursor, the only sign that the list has the keyboard is the ring around the list. 90b5902228 took that ring away from every list without saying so.

On main: the list has the keyboard, and nothing shows it.

![On main](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4f7a97af33fdc54dde50c14b2ab3e3bf131a1417c29da2478bbdb1acb40c5192.png)

Now: the ring around the list is back.

![Now](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f2a27c40f358c10f6afbb59963babc0fdee7d90cb99d01361610bc26ec407774.png)

When the row at the cursor draws its own ring, as in the Sessions module, only the row's ring shows once you press an arrow key.

## A press out of view

An agent can press and hover in a module's tile that you do not see, for example one past the window's edge. When it did so on an agent's row, the card you had open in your own tile closed.

| An agent presses or hovers a row in a tile out of view | On main | Now |
|---|---|---|
| You have a card open by hover | It closes | It stays |
| You have a card pinned | A press closes it | It stays, with the keyboard |

A row opens a card only while its screen is in your view.

## A test that failed on a busy machine

The tests of a script's time limit ask the stopped script one more question, to show that it still runs. That question had the 200 µs limit of the call under test, so it timed out when the machine was busy. It now has its own limit. This changes only the tests.
