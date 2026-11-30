The wire test that went red on main in run 46515508304 waited for Sigma's working state with a scan from the start of the event log. It matched the working frame from before the user's stop, and ended the continued run before attn had seen it start. Both subtests now wait for a working frame after the user's action, as the app does. The test joins the go landing-tests group.

The product gap this exposed, a server run that starts and ends inside one resolver pass, is still open on seed s-j6y5e9.
