# A surface opened from an ask takes the keyboard

A surface is a small form or list that an agent makes. When you open one from a link in an ask, you can now type in it at once: the keyboard goes to its first field, as it goes into a text file opened the same way. Tab moves to the next field. Until now the ask's panel kept Tab to itself, so a form's second field needed the mouse.

Escape leaves the field, and a second Escape takes you back to the answer you were writing.

In the clip, an answer is started, the surface is opened, a tag is typed into it without a click, and two presses of Escape return to the answer. Then attn's theme changes in the background and the typing stays in the answer.

![Typing in a surface beside an ask, then back in the answer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e015c8217083cdf57cb0d8deacae166f11d33136dc8821c5d914a33a15a6cb64.mp4)

```mermaid
stateDiagram-v2
  answer: the answer
  field: a field of the surface
  around: the surface, no field
  [*] --> answer
  answer --> field: press the link
  field --> field: Tab
  field --> around: Escape
  around --> answer: Escape
  around --> field: Enter
```

A web page or an artifact beside an ask still leaves the keyboard in the question. attn does not hear an Escape typed in a page, so the keyboard goes there only when you move it yourself.

The maintainers' feature map now also describes the tabs beside an ask that landed just before this.
