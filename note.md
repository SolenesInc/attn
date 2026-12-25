A module screen's form now sends its answers when the person presses the form's button. Before, the script behind the screen heard only that the button was pressed, and had to read each field separately.

A module author draws a form with `ui.form`. Its submit handler now receives `event.values`, which holds the text of every field and the state of every checkbox inside the form, under the names the author gave them. An empty field arrives as an empty string and an unchecked box as `false`.

Below, "Trip to Rome" was typed and Save pressed once. The upper result came with the press. The lower one is the older way of reading a field, which still works.

![One Save, read both ways](https://land-feed.caketroll.cloud/m/SolenesInc/attn/988802a5f3d297fd17a4732287e400a567be9b921c4181fef4a3f2d9fba01b4b.png)

## How the values are taken

```mermaid
sequenceDiagram
    participant Person
    participant Form as ui.form
    participant Script as Module script
    Person->>Form: types "Trip to Rome", presses Save
    Form->>Form: reads the inputs inside it
    Form->>Script: onSubmit, values.title = "Trip to Rome"
    Person->>Form: adds ", again"
    Note over Script: the first answer stays "Trip to Rome"
    Person->>Form: presses Save
    Form->>Script: onSubmit, values.title = "Trip to Rome, again"
```

The values are a copy made at the press, so later typing does not change an answer already sent. Each form sends only its own inputs. A separate button placed inside a form keeps its own handler and hears no values.

In the next picture, the lines at the bottom are what the script heard: two submissions of the first form, one of the second, and one press of the separate button.

![Two forms and a separate button](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f118403256a8c66a83af5aaeb7d4fdf5cce663f8c5ee4a6691d67ea935623b5e.png)

## Limits

- A checkbox in a module screen shows what the script tells it to, so the script must store each change and pass it back. A form described in JSON does this by itself.
- Inputs inside a `ui.list`, `ui.virtualList` or `ui.popover` are not included.
- These controls still need the experimental surfaces setting. The phone app does not turn it on, so it has no `ui.form` yet.

The guide and types that agents read when they write a module now describe the form and the checkbox.
