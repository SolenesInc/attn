# Guide diagrams

Render both sources after editing a diagram and commit all four files:

    d2 --layout elk <name>.d2 <name>.svg
    mermaid-ascii -f <name>.mmd > <name>.txt

Read the `.txt` after rendering. When it does not read well, simplify the
diagram; the page's prose carries the detail.

Install the tools with `brew install d2` and
`go install github.com/AlexanderGrooff/mermaid-ascii@latest`.
