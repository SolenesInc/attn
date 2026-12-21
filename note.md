attn's Chromium now encrypts its cookies with a random key in the macOS Keychain, one entry per instance (`attn Safe Storage`), instead of a password every Chromium knows. Logins you already have move to the new key at the first start.

On an attn signed with the self-signed development certificate, macOS asks for the entry once after each update. Choose Always Allow. After Deny or Allow, browser tiles run on WebKit until attn restarts, and the logins stay. Opening attn with an older build afterwards deletes the logins in its Chromium.

Chromium also ignores switches on attn's own command line now, so another program cannot turn the key off or open a debugging port that way.

![The prompt after an update](https://land-feed.caketroll.cloud/m/SolenesInc/attn/826815b74e8d42e5591e9c41813b9f92cab15f9dbf9b22888a59324fccf043f8.png)
