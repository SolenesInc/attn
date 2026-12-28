Installing a plugin that was not there now gives you an enabled plugin, also after an uninstall that a daemon stop cut short.

An uninstall removes the plugin's files and then forgets that you had disabled it. A daemon stop between those two, such as a restart or an Update, kept the disabled mark, so installing the plugin again gave you one that was switched off. A fresh install now clears an old mark. Installing over an existing copy, updating and reloading keep your choice.

The uninstall keeps its order on purpose: forgetting the mark first would let a stop switch a disabled plugin back on.
