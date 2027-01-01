# Colors

A color scheme sets every color Attn draws: the interface and the terminals,
once for dark and once for light. The `theme` setting picks dark, light or
system, and the scheme supplies the colors for whichever appearance is in
effect. Attn's own scheme, `attn`, is the default.

Overrides change individual colors on top of the scheme, or derive a UI palette
from seed colors. Your home daemon stores both settings.

## Pick a scheme

Attn comes with six schemes:

- `attn`, the default. Neutral surfaces, near-black in dark and near-white in
  light, with the colors of attn's cat logo: magenta marks the agents waiting
  for you, cyan the agents at work, and violet the keyboard's focus ring.
- `classic`, attn's colors before the cat logo: neutral grays with an orange
  brand color.
- `catppuccin`, Catppuccin Mocha in dark and Latte in light.
- `catppuccin-frappe`, Frappé in dark and Latte in light.
- `catppuccin-macchiato`, Macchiato in dark and Latte in light.
- `tokyo-night`, Tokyo Night in dark and Tokyo Night Light in light.

Latte, Catppuccin's light flavor, is the light side of all three Catppuccin
schemes: pick any of them and set the theme to light. The Catppuccin and Tokyo
Night schemes keep their palettes' colors, a little lighter or darker where
needed so text stays readable on its background and each session state keeps a
color of its own.

In the app, open Settings → Appearance and pick one under Theme. Each scheme
shows a few of its colors for the appearance in effect.

From a terminal, set `color_scheme` to a scheme's id:

```sh
attn settings set color_scheme catppuccin
```

Attn refuses an id it doesn't know, and the error lists the schemes it has. A
scheme saved before Attn removed it, such as `night`, draws in `attn`'s colors. To
go back to Attn's colors, clear the setting:

```sh
attn settings set color_scheme ""
```

## Override colors

`color_overrides` holds JSON with an appearance (`dark` or `light`), a group
(`seed`, `ui`, or `terminal`), and color names with their colors. Give only the
colors you want to change. A `ui` color is `#rrggbb`, or `#rrggbbaa` with an
alpha byte. A `seed` or `terminal` color is `#rrggbb`.

```sh
attn settings set color_overrides '{"dark":{"ui":{"bg_app":"#24273a"},"terminal":{"bg":"#24273a","bright_black":"#7f849c"}}}'
```

A `seed` group derives a full UI palette from whichever base colors you give:
`bg`, `neutral`, `accent`, `ink`, `error`, `warning`, `success`, and `focus`.
Every seed name is optional and falls back to the chosen scheme. If you set both
`bg` and `neutral`, `bg` takes precedence.

```sh
attn settings set color_overrides '{"dark":{"seed":{"bg":"#141820","accent":"#5ecad6","ink":"#e8ecf2"}}}'
```

Any `ui` overrides in the same appearance layer on top of the derived palette.
If `ui` overrides change a surface (`bg_app`, `bg_tile`, `bg_panel`,
`bg_elevated`, `bg_selected`) or a fill (`accent`, `primary`, `brand`), Attn
adjusts any paired text, focus, state mark, or `on_*` colors you did not set so
they stay readable. Attn never changes a `ui` color you set explicitly.

The overrides apply to whichever scheme is chosen, so they stay when you switch
schemes. Setting `color_overrides` replaces every override at once. To keep
the ones you have, read the current value with
`attn settings get color_overrides` and add to it.

Attn refuses a value it can't use, and the error says what to fix:

- An unknown color name. The error lists the names in that group.
- A color in the wrong format for its group. The error says which value is wrong.
- An appearance other than `dark` or `light`, or a group other than `ui`,
  `terminal`, or `seed`.

```console
$ attn settings set color_overrides '{"dark":{"ui":{"bg_ap":"#24273a"}}}'
settings set: daemon error: color_overrides: dark.ui.bg_ap is not a color name; ui names: accent, annotation, bg_app, …
```

While overrides are set, Settings → Appearance shows "Custom colors" under the
schemes, with a Reset button that removes every override. From a terminal,
clear the setting:

```sh
attn settings set color_overrides ""
```

## Match Claude Code's colors

Programs in a terminal that use the terminal's 16 colors, such as your shell
prompt, `ls` and `git`, take the scheme's terminal colors. Programs that choose
exact colors of their own keep them. Claude Code's `dark` and `light` themes do
this, so diffs and message boxes keep Claude Code's colors whatever scheme you
pick. To match the scheme, choose another theme with `/theme` in Claude Code:

- **Dark mode (ANSI colors only)** or **Light mode (ANSI colors only)** use only
  the terminal's colors, so they follow any scheme. Diff lines lose their
  tinted background.
- A custom theme made from your scheme's colors keeps the tinted diff lines.
  Claude Code reads custom themes from `~/.claude/themes/` and from plugins.
  Pick a theme again when you change scheme.
