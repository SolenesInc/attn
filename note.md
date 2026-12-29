A test on main was red since bots' workers got rules of their own. Nothing was wrong in attn.

attn records how it launched each agent, so that a restarted attn can go on with it. That record now also says whether a bot started the agent. One test compares such a record with a stored sample, and the sample did not have the new entry. It has it now. A record written before the change still reads: attn takes the missing entry as "no".
