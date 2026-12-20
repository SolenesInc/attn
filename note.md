attn-tile can now draw a **surface**: a tree of nodes a program keeps in a module's data and attn draws in its own look (plot s-af5tq5, child 1). Nothing uses it yet; child 2 wires it behind `surfaces_enabled`.

- `internal/surface/catalog` names the kinds (row, col, card, text, md, badge, date, check, field, button) and generates their Go, Rust, Luau and reference forms.
- `ui.surface({from = ...})` draws one, a memo per node, so one changed node rebuilds only itself and its ancestors. A `list` column draws only the rows near the view.
- An action runs once until its outcome; a refusal puts the person's change back and shows the reason. A field follows the program's value until the person types in it.

On an M5, one changed node of a 4,000-node board costs 0.016 ms p99 to walk and 1.8 ms p99 for the whole frame; tables for the Mac and Linux are on s-cy60r4.
