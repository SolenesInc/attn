On an iPad, you can type a reply again after you swipe back to a chat or terminal. In a wide window, with the list at the left, the keyboard used to cover the reply field once you had opened a page over the session, such as its files, and swiped back. It stayed that way for the other sessions you opened from the list, and the next swipe back did nothing. An iPhone was not affected.

While pages slide, a chat waits before it makes room for the keyboard, so that a page on its way out does not jump. The part of the app that slides the pages, the stack, decides when they have come to rest. It waited for the page underneath to finish moving. On a phone that page slides in from the left. Beside the list on an iPad it stands still, so its end never came.

```mermaid
stateDiagram-v2
  state "Pages moving, keyboard changes wait" as Moving
  state "At rest, the reply field makes room" as Rest
  Rest --> Moving: swipe back begins
  Moving --> Rest: phone, the page underneath has slid in
  Moving --> Rest: iPad, the page on top has gone (new)
```

The stack also rests at once when you pick another session while a page is still sliding in, because the new one opens in place.

This was checked in the phone app's tests, which now end a slide only for a page that really moved, as the phone does. It was not tried on a real iPad.
