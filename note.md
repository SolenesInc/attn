The shelf frame's edge draws over the entries again, so hovering the frame reaches it wherever the pointer is.

Fixes red main from 74d3a195e: native-shelf-layout (sidebar_open) and native-shelf-peek (a_reply_reaches_the_terminal_at_its_size) both reproduced on Linux at cd20d2ceb and pass with this change. The width-control wire test now hovers the frame over an entry and fails without the fix.
