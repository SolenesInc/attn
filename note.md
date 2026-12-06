A sign-in started in a model picker outside a chat, such as Manage crew's launch model, now keeps running after the picker closes. Before, the next sync cancelled it, so reopening the picker started over instead of returning to the browser or terminal step. This fixes review-main's P1 1524d58 against D12 of the model-picker plan.

A chat's sign-in still ends when its tile closes. A sign-in started on a Settings → Agents row still ends when Settings closes. ← in the setup or Cancel on the row stops any sign-in.
