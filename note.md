Phone fixes: honest closes, Forget revokes, and three ask nits (seed s-9bgb1j).

- A phone's command the home cannot decode now gets that command's own error answer, naming the field, and the phone stays connected. A command the home does not serve gets `unserved`, and the phone tells the user to update attn there.
- Forget on the phone first asks the home to revoke the pairing (`pairing_revoke`), so pushes stop. When the home is offline, refuses, or is older than api 13, the phone says what keeps arriving and offers Keep or Forget anyway.
- Ask screen: Copy says Copied or Not copied; a stranded ask names the Chief when one gets the answer; a file question says "Answer this in attn on your computer."

Home Gateway goes to api 13, additive only, with OLDEST still 10. api 12 was already on main with the phone's waits, so 12 could not tell a home that serves the revoke from one that does not.

![Forgetting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7282dc2a43d6444382ef1d4d143a0f1090dca8389e029e31e2dde5c47f47fe7e.png)
![Forget warning on Pairings](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a6c356ef91060176fc6f34a1a1116524598f30f77234be82c7de55b7809614f7.png)
![Copied](https://land-feed.caketroll.cloud/m/SolenesInc/attn/540e07039d0fdd1699c93a2f0969b38e36f3e6b578e62b08ba560f8d44979a40.png)
![Not copied](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bec4bc8e628e4507438ff3feea19ff0afcff9808fa49cc2e09117e5d56472b61.png)
