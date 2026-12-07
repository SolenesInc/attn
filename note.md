# Phone link cutover: the home refuses classical handshakes and drops HPKE

The home now answers only the post-quantum hybrid phone handshake (kinds 3 and 4). A phone app from before it sends kind 1 or 2: the home leaves it unanswered, and Settings → Phones marks that phone or the pairing code it scanned with "update the attn app on that phone". Push notes are sealed only with the pairing's push key sent over the hybrid session, so the daemon's HPKE sealing is gone and the plaintext cap rises to 2952 B.

This is the L3 step of the plot s-42z6nx. L1 and L2 kept the classical and HPKE paths for the old phone build; the phone build carrying U1 and U3 is installed and confirmed.
