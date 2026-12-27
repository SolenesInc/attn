pub enum Installs {
    /// The attn-workflow skill, and the Attn Stack beside it when it is on.
    Workflow { stack: bool },
    /// The Attn Stack alone, or its removal.
    Stack { on: bool },
}
