The example table viewer (`examples/modules/table`) no longer gets stopped by attn on wide tables or long text. It draws the columns that fit, says which they are, and shows the others with the left and right keys.

A module's tile that is past its drawing budget now draws a command's answer in the frame that the answer arrives, also when the window follows its scripts twice in that frame. Before, it could keep its old drawing for more than a second.
