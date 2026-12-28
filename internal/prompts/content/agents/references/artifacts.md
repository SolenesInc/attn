# Artifacts

An artifact is one self-contained HTML file that you publish for the user. attn stores a snapshot of the file at the home. The user opens the artifact from an ask on any machine (in the Mac app or in the browser on Linux) and on the phone, even after your session ends. Publishing requires the setting `artifacts_enabled`, which is on by default, and `attn settings get artifacts_enabled` says whether it is on.

Publish an artifact when the user needs to try a web page, a mockup, or a prototype with icons, a text field, a scroll area, or several layouts. For the layout, flow, or key handling of attn's own UI, open a surface instead when attn's built-in controls can draw it (`attn surface guide`, with the setting `surfaces_enabled` on). When they cannot, write a module whose tile screen your Luau script draws (`attn module guide`, with the setting `modules_enabled` on). The user tries a module's screen only in the app on a computer. An ask opens on the phone too, with its artifacts and the surfaces that it links. For screenshots or GIFs that you already have, put them in the ask: its gallery pairs and plays them in the app and on the phone.

Do not start a local web server: the phone has no HTTP route to your machine, and a snapshot stays available after your session ends. Do not publish to an outside service: attn stores the artifact and shows it to the user itself. Do not link an HTML file's path in an ask: a linked file is not an artifact, so it has no snapshot, no versions and no comments.

## Publish and replace

```sh
attn artifact publish checkout.html --name checkout-flow --states cart,paid
```

The command prints the artifact's address, such as `attn://artifact/art-7k3f9m`, and an address on your machine, `http://<id>.localhost:<port>/`. Open that address in a browser on your machine, or fetch it with `curl`, to look at what the user will see. An artifact's name is unique within its owner: the seed you tend, or your session when you tend none. Link `attn://artifact/<id>` in an ask so it opens on Mac, Linux, and phone; in a Mac terminal reply, the bare address is also clickable and opens in a tile beside the conversation.

An artifact opens on a phone screen (such as 390 px wide) as well as on a computer screen, so make it work well at both widths with readable text. Give every keyboard action a button or control in the artifact so the user can tap it on a phone. Pass `--width <px>` only for an artifact that cannot reflow to 390 px: the phone then shrinks the whole page to fit, shrinking body text with it.

To change the artifact, edit the file and publish it again under the same name. Publishing new bytes under the same name stores a new version at the same address, and publishing identical bytes adds nothing. An artifact the user has open stays on the version they opened and offers a button to load the new version. A publish without `--states` or `--width` keeps those of the last version. To change only the states or the width, publish new bytes: identical bytes add nothing and keep the last version's states and width. Publishing under a different name creates a second artifact, so keep the same name when the user asks for a change.

- `attn artifact publish <file.html> [--name <name>] [--states <a,b>] [--width <px>] [--json]`: publish an HTML file as an artifact, or a new version of one

## What the snapshot holds

- attn inlines files loaded by relative path: images, CSS `url()` assets (such as fonts), audio, video, scripts, and stylesheets.
- A link to a sibling file, such as `<a href="other.html">`, is dead in the snapshot. Put everything in one HTML file.
- attn does not fold in an iframe, frame, object or embed loaded by relative path, so it shows empty.
- A policy blocks every network request from a published artifact. Use system fonts, or include any fonts and scripts locally.
- attn refuses a version over 12 MiB.

`attn artifact publish` warns about each link to another file, each file the page names that is missing, each relative iframe, frame, object or embed, `--states` given to a page that never reads `location.hash`, and a version over 2 MiB.

## Variants and states

To show several variants or states, put them all in one artifact. Give each one a URL fragment, such as `#cart`, `#paid`, or `#paid/receipt`. Read `location.hash` when the artifact loads, listen for `hashchange`, and show the matching variant. Add a control in the artifact that switches between variants. List the fragments (without `#`) in `--states` when you publish so an ask can link to each one.

## Ask about an artifact

Link the address that `attn artifact publish` printed in the ask's markdown, with one link per state:

```markdown
Try each layout: [list](attn://artifact/art-7k3f9m#list), [cards](attn://artifact/art-7k3f9m#cards).
```

Keep the questions in the ask: the user answers there after they try the artifact.

The answer lists each artifact of the ask that the user opened in the app they answered from, with the version it showed when they sent, so you can tell when they answered on an older version than your latest. The Mac app and the phone list them. The browser on Linux does not, so an answer from there lists none. An answer that lists none says nothing about which version the user saw.

Most artifacts need no answer of their own: the ask's questions are enough. Call `window.attn.answer({question: "<key>", choice: "<label>"})` with a question's key and one of its choices, or `{question, text}` for a written answer, only when the answer is something the user makes in the artifact and could not easily retype in the ask, such as a color they tuned, a layout they arranged or text they edited, and only when they commit it, not when they switch tabs or states. attn shows it as a proposed answer on the ask and sends nothing until the user sends. The call's promise rejects with why when the ask cannot take the answer. The browser on Linux has no `window.attn`.

## Comments

In the Mac app, in the browser on Linux and on the phone, the user can select an element on the artifact, type a comment, and send it. The comments reach whoever tends the seed that owns the artifact, or else the session that published its latest version while that session runs, as one message. With no tender and no running publisher, the user cannot send comments. The message names the artifact, its version, the window size, and, for each comment, the element's text and place. A comment points at one element. Fix what the user describes everywhere it applies. Edit the file, then publish it again under the same name. Do not open a new ask for the new version: the artifact the user has open offers it.

## Other commands

- `attn artifact list [--json]`: list this profile's artifacts with their sizes
- `attn artifact show <name|id> [--json]`: show one artifact and its versions
- `attn artifact withdraw <name|id> [--json]`: withdraw an artifact and delete every version
