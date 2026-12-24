# A seed's slug gets its mark on the phone

When an agent names a seed by its slug, the phone now shows that seed's state mark before it, and a press opens the seed. Before, the phone did this only for ids like `s-0dvhhs`, so the same reply looked half-linked on the phone and fully linked on the computer.

Below is one reply on the computer (left) and on the phone (right). Every seed has its mark on both, by slug and by id. `well-known` and `--ff-only` stay plain, and `fix-s-0dvhhs` marks only the id inside it.

![One reply on the computer and on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2f56dfed0ec21e0dbc4c468887ec9c7fda11ce39320d781bcf0b47fb45bd5846.png)

Asks follow the same rule, including a slug written in backticks:

![An ask on the phone that names two seeds by slug](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b2cb2811b5efa9b6e3feb9d6a96b74c97c8cc7672e00b858d3f5fac3a180231a.png)

A slug looks like any hyphenated word, so the phone cannot tell one by its shape. It asks the home which of the words are slugs:

```mermaid
sequenceDiagram
    participant Phone
    participant Home
    Phone->>Home: seed_lookup, slugs: reword-empty-cart, well-known
    Home-->>Phone: reword-empty-cart is s-vvzmwt, parked
    Note over Phone: marks reword-empty-cart,<br/>leaves well-known plain
    Home->>Phone: the garden changed
    Phone->>Home: asks about the words again
```

The phone asks about a word once per home, and again only after that home's garden changes. It waits until a word is fully written before asking. When two seeds share a slug, the newest one answers.

`slugs` is a new optional field of `seed_lookup`, from Home Gateway api 41. A phone paired with an older home does not send it, and slugs stay plain there until that home updates. Older phones see no difference.
