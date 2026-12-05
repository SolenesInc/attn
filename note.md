Fixes bug 768ca3f from main review: popped-out windows never loaded harness or provider logos.

- Wire test a_popped_out_chat_draws_its_providers_mark_in_the_model_picker fails on origin/main and passes here (each of the three parts proved necessary by reverting it).
- verify-tests: no findings. verify-harness: no findings; make lint-harness passes.
- Adversarial reader (Sonnet, one step below Opus): no P0/P1; its repaint nit is folded in.
