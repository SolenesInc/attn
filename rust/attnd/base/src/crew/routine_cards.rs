use attn_harness::chatlog::Outcome;

pub fn could_not_finish(outcome: &Outcome) -> bool {
    *outcome == Outcome::FAILED || *outcome == Outcome::CUT_SHORT
}
