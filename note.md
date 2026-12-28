# A document stays where its reader left it

A document used to come back at its top after a change of desktop or profile, or a restart. Only the drawn view held the scroll position, and a tile's view is dropped when it leaves the screen.

It now comes back at the same paragraph, at the same height, in the first frame that shows it. This holds for markdown tiles, plain files, seeds, asks, the garden reader and Notebook notes. A heading or line link still goes where it points.

- **What is kept:** for each profile, desktop and tile, hashes of the top paragraph and its neighbours and the offset into it. No document text. At most 100 places, in the app's own preferences.
- **When it is written:** once, 0.3 s after scrolling rests, and on quit.
- **Edits while away:** the paragraph is found again by its hash. If it is gone, the document opens near it.
- **Also kept in memory:** a half-written comment, the find field, the caret and undo history, which the same switch lost.

Before: a trip to desktop 2 and to Home loses the place.

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2418216ad6eb4776f3311496ead7f5f8cbc9448d2c62d989934157533975543c.mp4)

After: trips to desktop 2, another profile and Home.

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f35167a8cbb765cf47055d88b98f187d3f49a925da8cdc161040d2287ad7734c.mp4)

**For reviewers:** a document's tile is now placed only once the new profile's settings arrived, because the Notebook's root comes with them. The daemon always sends them right after the arrangement. `attndoc_entity_chips_isolate_profiles_and_degrade_to_fallback_labels` sent the two the other way round, so its order changed to the daemon's.

`places_a_handover_where_the_user_says_when_the_saved_folder_cannot_be_reused` scrolls the garden page, so it now waits past the one save 0.3 s after scrolling rests before it checks that the app is idle.

**Not in this change:** chats, module screens and terminals also lose their scroll position on the same switch.
