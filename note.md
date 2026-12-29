`buildahead` now stops compiling as soon as other work on the machine reaches 1 core (down from 2), and waits until other work drops below 0.5 cores (down from 1) before starting again.

On `attn-linux`, landing gates ran 23 seconds slower beside a working builder (101–102 s median vs 78 s without) because the builder did not yield until 31–41 seconds after the gate started. A lone builder never measured more than 0.42 cores for other work over 35 minutes of samples, so 0.5 / 1.0 yields earlier without false stops.
