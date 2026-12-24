# The phone keeps a linked file whole, and a diagram's text stays text

**A file opened twice.** When you opened a linked file on the phone, went back while it arrived and pressed the link again, two transfers wrote to the same partly saved file. The result was too long, and a video would not play. The phone kept that broken file, and on iOS it also blocked every later try.

Now the newest press takes the transfer over, and the older one stops before it writes again:

```mermaid
sequenceDiagram
  participant A as First screen
  participant P as Partly saved file
  participant B as Second screen
  A->>P: 0 to 4 MB
  B->>A: the link is pressed again: stop
  B->>P: goes on from 4 MB
  B->>P: the rest, then it becomes the file
```

A partly saved file that is longer than the real one is thrown away, and a finished file replaces whatever stands in its place, so phones that hold a broken file repair it at the next opening. When the phone cannot write, the screen says so in a sentence with Try again, where it used to go blank.

The same presses on iOS, before on the left and after on the right: the old app ends with a video it cannot play, and the new one plays it.

![Before: the video cannot play. After: it plays](https://land-feed.caketroll.cloud/m/SolenesInc/attn/992d1528ee23bf5e08a710d6861dd17d2ccc297501ebc832d9065e14f0d3e0d0.png)

**A diagram's text.** The phone draws diagrams in a small web page. Text in a diagram that held `</SCRIPT>` in capitals could end that page's script and start its own, which could then reach the network. The text can no longer leave its place. Each of the phone's four pages for diagrams, zoom and pictures now also carries a policy that runs only attn's own scripts and loads nothing from the network. A diagram that names a picture on the network therefore shows without it.

Before: the diagram fails, because its text ran as a script.

![The old app shows a script error](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1a5d4111bcf0dfc9fe66a028d7be723ade70481496360c84e7e3960418acf64e.png)

After: it draws, and zoom and the picture gallery work as before.

![Diagrams, zoom and the gallery on iOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dee652b8a85abdec7bef0e681c92ad16ba579ba5a57db03a43bde6128c97f31c.png)

Both were checked on the iOS simulator and the Android emulator, not on a real phone.
