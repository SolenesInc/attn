C48 run 2: agy's sign-in card asked for "the code or that page's address". agy's callback page (antigravity.google/oauth-callback) removes ?code from its own address as it loads, so a pasted address can never work there; agy answers invalid_grant "Malformed auth code." The Orchestrator asked for the words to follow each sign-in's method.

- Protocol: ChatSignIn gains an optional `paste` (`code` | `address`) that names what a sign-in with a url takes back. The daemon sets it from Sigma's interaction: `paste_code` gives `code`, `browser` gives `address`.
- The card asks for exactly that: "Once you've signed in, it shows a code: copy it and paste it here", or the address of a page that doesn't load. A daemon that doesn't send `paste` keeps the old words.
- Daemon wire tests assert `paste` for agy (code) and openai (address). A new app wire test checks the card's words and the field label for each.
