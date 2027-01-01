# The home says when a short name means exactly one thing

People and agents write short names for things: a seed's slug such as `fix-total`, or a session's short id such as `ag-7yd2rk`. Two seeds can have the same slug, and two sessions can share a short id. Until now the home answered a shared slug with the newest seed and did not say that there were others. An app could not tell a sure match from a guess.

The home now answers that question for the desktop app and the phone. It looks through the whole profile, including closed seeds that the app never loaded. Nothing on screen changes yet. The next landings use the answer to make ids in text copy and open the right thing.

Say a profile has two seeds called "Fix the total" and one called "Old export". The app asks for both slugs:

```text
ask      slugs: fix-total, old-export
answer   seeds:          the newest "Fix the total", "Old export"
         resolved_slugs: old-export
```

The old part of the answer, `seeds`, is the same as before, so phones that are already installed keep working. The new part names only the slugs that are certain.

```mermaid
flowchart LR
  A[A short name in a text] --> H{How many in this profile?}
  H -->|one| R[The answer names it]
  H -->|several or none| N[The answer leaves it out]
```

A phone can also ask about a session's short id. An open session goes before closed ones, which is the rule that attn's commands already follow. If two open sessions share a short id, neither is named. Once one of them closes, the short id names the other.

An empty list means "none of these is certain". A missing list means that the home is too old to know. An app needs to tell these apart, so the home sends the list even when it is empty.

Questions on the phone also carry the id of the seed that they are about, even when the question is too long to show there.
