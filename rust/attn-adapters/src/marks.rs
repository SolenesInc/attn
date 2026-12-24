use attn_harness::harness::Logo;

fn logo(view: f64, body: &str) -> Logo {
    Logo {
        view,
        body: body.into(),
    }
}

pub fn claude() -> Logo {
    logo(
        257.0,
        include_str!("../../../internal/harness/internal/marks/claude.svg"),
    )
}

pub fn openai() -> Logo {
    logo(
        411.0,
        include_str!("../../../internal/harness/internal/marks/openai.svg"),
    )
}

pub fn antigravity() -> Logo {
    logo(
        24.0,
        include_str!("../../../internal/harness/internal/marks/antigravity.svg"),
    )
}

pub fn codex() -> Logo {
    logo(
        24.0,
        include_str!("../../../internal/harness/internal/marks/codex.svg"),
    )
}
