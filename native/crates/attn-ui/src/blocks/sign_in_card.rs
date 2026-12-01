use rune::{El, col, el, row};

use crate::Tokens;
use crate::system::{Radius, Said, Space, Type, door, words};

/// One provider's account on one machine and its one next action: what the chat's dock shows
/// above its composer until the provider is ready, and what Settings → Agents shows under the
/// provider's row while it signs in or installs.
pub struct SignInCard {
    key: String,
    title: Said,
    said: Option<Said>,
    body: Option<El>,
    actions: Vec<El>,
    aside: Option<El>,
}

impl SignInCard {
    /// The card keyed `key`, under `title`, keyed `{key}.title`.
    pub fn new(key: impl Into<String>, title: impl Into<Said>) -> SignInCard {
        SignInCard {
            key: key.into(),
            title: title.into(),
            said: None,
            body: None,
            actions: Vec::new(),
            aside: None,
        }
    }

    /// The sentence under the title: what stands and what the next action does, keyed
    /// `{key}.said`.
    pub fn said(mut self, said: impl Into<Said>) -> Self {
        self.said = Some(said.into());
        self
    }

    /// What the person works in, across the card under the sentence: a field for the pasted
    /// answer, or the sign-in shell.
    pub fn body(mut self, body: impl Into<El>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// An action on the card's last line, after those before it: the first is the main one.
    pub fn action(mut self, action: impl Into<El>) -> Self {
        self.actions.push(action.into());
        self
    }

    /// What stands at the end of the last line, such as the key that cancels.
    pub fn aside(mut self, aside: impl Into<El>) -> Self {
        self.aside = Some(aside.into());
        self
    }

    pub fn build(self, t: &Tokens) -> El {
        let head = door::gap(col().w_full(), Space::S4)
            .child(
                words(self.title.clone(), Type::Body, t.text_primary)
                    .key(format!("{}.title", self.key))
                    .wrap(),
            )
            .children(self.said.map(|said| {
                words(said, Type::Small, t.text_secondary)
                    .key(format!("{}.said", self.key))
                    .wrap()
            }));
        let foot = (!self.actions.is_empty() || self.aside.is_some()).then(|| {
            door::gaps(
                row().w_full().flex_wrap().items_center(),
                Space::S8,
                Space::S8,
            )
            .children(self.actions)
            .child(el().grow(1.0))
            .children(self.aside)
        });
        let card = door::gap(col().w_full().fill(t.bg_elevated), Space::S12)
            .child(head)
            .children(self.body.map(|body| body.w_full()))
            .children(foot);
        door::corner(door::inset(card, Space::S12, Space::S12), Radius::Panel)
            .key(self.key)
            .role("group")
            .label(self.title.text())
    }
}
