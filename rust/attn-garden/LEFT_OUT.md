# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place. A package that is not named leaves nothing out.

## All packages

- Go's tests one by one. `internal/rustvalues` prints Go's answers to `testdata/values.json`, and the tests here compare each. `tests/layouttree.rs` holds the properties of a layout.
- Go's nil list. `encode` writes `[]` where Go writes `null` for a list that nobody filled, such as `leaf_ids` or `children` of a plan. Both read both.
- Go's zero value of a type that may hold nothing. `Option` takes its place, and a verb, a claim, a state and a code are enums, so the refusals and panics for a value that is none of them have no path.
- Constants that generators already carry over. `attn_protocol::go_values` holds them, such as the statuses, `MaxSearchResults`, `BedVerbs` and `LifecycleMoves`.
- JSON that only Go's reader takes, and no writer of these records produces: a name in another case, a field given twice, and a whole number written as `-0`. The words of a refusal are serde's.
- A null inside a list of texts, which Go reads as an empty text. No writer of these records produces it, and the record is refused. So is a member whose `icon_png` is not plain base64.
- Text that is not UTF-8. A `String` cannot hold it.

## crew

- The daemon's own use of `KeyRefPrefix` and `HandoffStampLayout`. The daemon that is converted later reads a handoff's date and an automation's member with its own pattern.
- oksvg, which draws an SVG icon in Go. `resvg` draws it here, as SVG says. Masks and clip paths are not drawn, as in Go, and stay in the SVG that is kept. The pictures differ in these ways:
  - A stroke is as wide as the file says. oksvg does not scale the width with the icon, so on a 24 by 24 icon it is half as wide.
  - Round line ends, `rx` of a rectangle, `fill-rule="evenodd"`, `userSpaceOnUse` of a gradient, the `viewBox` of a `<symbol>`, a `<use>` that comes before its target, and a list of points with one number too many are drawn. oksvg ignores each.
  - `rgba()` is translucent. oksvg blends it with black. `rgb()` with a percentage beside a number reads each as a percentage.
- Icons that Go refuses with "attn cannot draw this SVG", because oksvg cannot read a value. They are drawn. A value that SVG knows, such as `#ffff`, `rebeccapurple`, `inherit` or a `width` of `1em`, counts, and one that nobody knows, or a reference to a gradient that is not in the file, counts as not given.
- Icons that Go draws and this crate refuses with "attn cannot draw this SVG":
  - Groups that `<use>` each other, and a `<use>` that multiplies the drawing past a million nodes. Just below that limit a drawing took 10 seconds and 3 GB of memory, so `parse_icon_svg` belongs on a thread that may wait.
  - A `viewBox` with units or semicolons, or one without an area beside a `width` and a `height`.
  - An SVG nested deeper than 1,024 levels.
- The tables of XML names of encoding/xml. A name beyond ASCII is made of Unicode's letters and digits, so `e` with a combining accent refuses the icon, and `ª` does not. No element or attribute that is kept has such a name.
- A few spellings of a number in the colour of a style, such as `1e999%`, `+nan` and `0x1p-2`, and `transparent` with a long s. They decide whether that one declaration is kept.
- The order of two faults in one broken XML file, and `version=version="1.1"` in its declaration.
- The ending `.pending` of a handoff that is being written. After a crash the Go daemon still passes over the file, and logs that it is no letter.

## garden

- `Standing` as an interface. The caller tells the three facts that a move needs in the struct `Standing`: the tender's claim, whether the one who asks is above it, and its name.
- The order in which `ValidateLinkedDocument` names a wrong field. It is fixed here, and random in Go.

## garden/events

- `Declarations`, `Build` and the checks of the catalog when attn starts. The events are constants with a type for each payload, so what those checks refuse does not compile.
- `Vocabulary`, `Audience` and `RoleResolver`. `recipients` takes the parties of the seed that the caller looked up, and a function that tells whether a session reads an address.

- The fault that a refused payload is told by when it holds several, and the words of Go's JSON reader. The payload is refused in both.

## layouttree

- Go's panics on a stored layout whose split has not two children: fewer in `LeftNeighbour`, more in `MoveInStack`. The answer is that there is no neighbour and no move. `Validate` refuses such a layout in both.
- An empty id among the live leaves. Go reads it as no leaf, and `next_in_position` answers with it. `Validate` refuses it too.

## profiles

- `Errorf` and `CodeOf`. `Error` holds its `Code`.
