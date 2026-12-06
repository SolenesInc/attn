# Right-to-left rows hang their marks on the side they start

On a right-to-left heading, list item, task or quote, the marks shown beside the caret's line (`## `, `- `, `- [ ] `, `> `) drew inside the text. They now hang right of the row, outside the text, read right to left. The caret among them, a press on them, and word moves across them follow that side. Left-to-right rows are unchanged.

A task holding right-to-left text laid out left to right, because its box is a letter of the icon font, which counts as left-to-right text. The box now sits in a bidi isolate, so the text sets the row's direction, as it already did after a list bullet. Alt+Left and Alt+Backspace there move and delete one word.

Trade-off: a quote's `>` on a right-to-left row draws mirrored, as `<`, as Unicode bidi draws any `>` in right-to-left text.

The Hebrew shows as boxes only because the tour's offscreen renderer has no Hebrew font.

Heading, task and quote on right-to-left rows, then a left-to-right heading for comparison:

![RTL heading](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8296c23bed074dbb8ac02464d3b9872002a95b9f8d8e8daca4dc1fc096e1fb80.png)
![RTL list item](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a19a748d7eb41e94cebda64617c2400761c21e2a5f9061ae15dd489f435d3951.png)
![RTL task](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6844b0adceb2bbc9f39b9121b9613a4235085c189e296f7d86b2a3c7dd88ca23.png)
![RTL quote](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f51ec8cb2a300ca01d4e21de19344901d32a9383d55aaa4bf690b8162d8efd37.png)
![LTR heading](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5c37a9f353a01f2d04e4f4a2e96595539d17a1a7267a7da2169b6fd50583cd55.png)
