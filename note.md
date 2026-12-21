Refusing a call in an OpenCode chat no longer shows "The run failed". OpenCode ends its turn on a refusal by design and reports it as `cancelled`; attn now ends that run without a failure and sends the person's words as the next message. When OpenCode asked about parallel calls, refusing one left a dead card for the other and held the words back; attn now answers a request whose call has already ended.

An agy chat's approval card now shows its command in the same code block as the other agents' cards.
