Two fixes for chat accounts, from review-main.

- Bug 9318811: when an outpost went away and came back while its provider listing was pending, the refusal stuck, because the app compared the reach's value. That's why the outpost's accounts never showed in Settings or the dock. Now each machine's reach counts its changes. A refusal asks again once the count has moved, at once when it moved while the request was pending. A successful empty listing still stays cached.
- Bug 7fecd63: Cancel on an install card cleared the download at once and ignored the answer. Sigma refuses a cancel while it verifies a download, so the card offered Download while the install still ran. Now the download stays until its own answer, and a refused cancel says why on the card.

Wire tests reproduce each ordering in the dock and in Settings → Agents. Each fails when its fix is reverted.
