# The app's screenshot tour compiles again

Two landings met on `main`: one added a call to a helper of the screenshot tour, and the other gave that helper one more argument. `make check-native` failed since `f6884eb69d`. The call now passes the theme, so the light picture of a chat's live thoughts is light too.

Nothing changes in the app itself.
