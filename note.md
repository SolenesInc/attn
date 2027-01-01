Agents can now sort your desktops for you. An agent can move any kind of tile to another desktop: a chat, a seed, a document, a browser, a surface or a module's tile. Before this, `attn terminal move` moved only terminals, so a chat had to be dragged by hand. An agent can also name a desktop, or take its name away.

In this picture, the chat "Release notes" moved itself to desktop 4, which did not exist yet, and named it "Summer release". The seed was then sent after it. Look at the sidebar on the left. The person at the screen stayed on desktop 1 the whole time.

![Two shells on desktop 1, and a desktop 4 named Summer release with a chat and a seed in the sidebar](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a1e0e8581cfea205b9b9b5fea40cea7fd71c5502ea157195480b61fcf96564e.png)

The commands behind it, with what they print:

```console
$ attn tile move 4
moved pane-c402a992… to Desktop 4 (…/desktop_4)
$ attn desktop rename 4 "Summer release"
Summer release (…/desktop_4)
$ attn tile move tile-seed-s-hr5qnx "summer release"
moved tile-seed-s-hr5qnx to Summer release (…/desktop_4)
$ attn desktop rename "summer release" --clear
```

With no tile named, `attn tile move` moves the caller's own tile. A chat or an agent can also be named by its session. Agents that call attn from scripts have the same two commands as `tile_move` and `desktop_rename`.

**Who may move what.** This extends the rule that terminals already had:

```mermaid
flowchart TD
  ask[An agent asks to move a tile] --> chief{Is it the Chief?}
  chief -- yes --> ok[It moves]
  chief -- no --> kind{What does the tile show?}
  kind -- a shell --> ok
  kind -- an agent or a chat --> chain{Itself, or below it<br/>in its delegation chain?}
  kind -- a seed, document<br/>or other tile --> part{Is the agent, or one below it,<br/>on that desktop?}
  chain -- yes --> ok
  chain -- no --> no[Refused, and told to ask<br/>the user or the Chief]
  part -- yes --> ok
  part -- no --> no
```

Naming a desktop follows the last question: only an agent that has a part in the desktop may name it, or the Chief. Home always keeps its name.

The move is the one the app itself makes when you drag a tile, so the rest of the desktop behaves as it does there. A stack closes up when a tile leaves it, and a tile in its own window stays in that window. A desktop left empty and without a name goes away after 30 seconds, as before. One with a name stays.

`attn terminal move` works as it did. It now points to `attn tile move` when it is given a chat.
