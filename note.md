# A test that a restart does not lose a bot's workers

The Workers tab in a bot's details lists what a search of the garden answers. One existing test of that search now also stops and starts the daemon and asks again: the same workers must come back, in the same order. Nothing changes in the product.
