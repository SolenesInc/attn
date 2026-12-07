A phone's ask notification is cleared when the agent amends the ask. An ask pushed with inline reply kept its Yes/No or reply-text actions after an amendment, so a lock-screen tap answered the changed ask without the user seeing the amendment. An amendment still sends no second push; the ask stays open in the app. Fixes the review finding on daf4a57f6 (bug 6ec350c).

Also: the bell precedence wire test now reads `push_prefs_set_result` and the `push_prefs` event in either order.
