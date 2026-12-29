Six more Settings pages — Appearance, Attention queue, Agents and models, Chat, Approvals, and Models — now use the shared card layout introduced for Decision, Background agents, and Files and locations, with far less inline prose. No setting key, default, or control changed, and every removed explanation now lives in the Attn guide.

Each section groups related controls into rounded cards with short labels and keeps descriptive text only where a person could choose wrongly without it, such as YOLO approval behavior, crew members always starting when a seed's wait ends, and shortcut cues. Shared `SettingGroup` and `SettingItem` helpers in `attn-ui` (`region`, `list_keyed`, `block`, `stacked`, `dimmed`, and `title_el`) handle landmark regions, nested blocks, dimmed dependent rows when Desktop audio is off, and adapter orphan overrides inside their own adapter card. All search terms that previously lived only in section subtitles are preserved in `sections.rs` so queries like `tiers`, `Reset`, `session defaults`, and `settles` keep finding the same pages.

| Page | Before (visible UI words) | After | Change | After prose |
|---|---:|---:|---:|---:|
| Appearance | 369 | 98 | −73% | 35 |
| Attention queue | 341 | 120 | −65% | 30 |
| Agents and models | 212 | 135 | −36% | 69 |
| Chat | 118 | 62 | −47% | 13 |
| Approvals | 61 | 26 | −57% | 12 |
| Models | 44 | 24 | −45% | 0 |

Appearance before: paragraphs under every section and inline range prose on each field.

![Appearance before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/17a837a5eca32aeaa9c0b7a986327332b376dc40f2bc49cfd75597f61741c6ee.png)

Appearance after (bottom cards): Text size, Documents, Layout, and Navigation grouped into cards with short cues.

![Appearance after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3f8ab7a021036f75a9c9d8a0c9e6bf962802f582358a34266f3ef12572c87a01.png)

Appearance after at 800×600 with 1.5× text scale: controls and labels wrap cleanly inside each card with zero clips or overlaps.

![Appearance after small](https://land-feed.caketroll.cloud/m/SolenesInc/attn/365405544d825f9eafedcdf5180c1a5da167485016c9200180be856c6a0ce601.png)

Attention queue before: separate sections with multi-sentence descriptions above auto-settle, queue rules, and every sound channel.

![Attention queue before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7372456ba2d9f34ae1faab31420c407ad68ade77f2e826e5b8995473f3fbc029.png)

Attention queue after: Queue, Auto-settle, Sounds, and Muted lists in unified cards with single-line cues.

![Attention queue after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/604e3c0fa83a4fd13e75a8f6afbeda85abd76da7515aa9ebe9f0793a7715b7ce.png)

Agents and models after: Session defaults, Waiting seeds, Agents, and Model pricing overrides grouped into cards while keeping safety notes intact.

![Agents and models after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/387c7f9192e9afddfb93c6a65ac350592135d073c54223b0ef7738ab89342dd4.png)

Chat after: New chats, Compaction, and per-machine Agents cards with placeholders replacing inline hints.

![Chat after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2ba96c4db4100df3a2ce7e955a83f8624086a863a7bdaf097fad0f4e5f2b4c72.png)

Models after: adapter cards carry Refresh in the header, Light and Deep defaults as fact rows, and any retired overrides inside their own adapter card.

![Models after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cdc5c478acd89afc5dfc26344610201e32823f2ea20cce42e4c7be5489580d43.png)
