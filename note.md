# Two tests see every card of a chat again

`main` was red since f1b89d2930. That commit made the test helper `questionCards` return only the cards of questions, and two tests also read the cards of a routine and its run with it. Now `cardsOf` reads every card and `questionCards` only those of questions. No assertion changed, and nothing outside tests did.
