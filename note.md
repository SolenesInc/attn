C111 of s-ps8xkx (D22, the user's answer to ask a-7k1e8x): a module's sidebar screen draws in the attention queue flow alone; the desktop flow shows attn's own desktop sidebar and its chips whatever sidebar.screen names, and the screen keeps its state across a switch of flow. The palette's sidebar-screen commands show in the queue flow only. Behind modules_enabled.

Checks: wire 1720/1720, including the new modules::the_sidebar_screen_replaces_the_queue_flows_sidebar_alone_and_keeps_running_in_the_desktop_flow (it fails without the sidebar_drawn gate, and its palette part fails without the palette gate) and modules::a_press_on_a_row_of_the_sessions_sidebar_opens_its_agent; module tests now set the queue flow where they draw a sidebar screen; clippy; check-types; ./internal/setting.
Review (Sonnet, verify-docs + verify-tests + adversarial over every caller of sidebar_drawn): no P0/P1; doc drift fixed (setting description, guide).
Nothing under mobile/**.
