use std::rc::Rc;

use rune::{El, Key, KeyEvent, Tx};
use rune_kit::TextInput;

use super::{Apart, Card, Inline, MonogramSize, Standing, monogram};
use crate::Tokens;
use crate::system::{Button, FieldState, Look, Size, Type, line_box, words};

/// A card in a list that asks for a name and makes something by it, such as a bot.
pub struct NameCard<'a> {
    /// Its own key, which keys its parts: [`Self::field_key`], `.make`, `.cancel` and
    /// `.make.error`.
    pub key: &'a str,
    /// What its field reads as.
    pub label: &'a str,
    pub placeholder: &'a str,
    /// The words of the button that makes it.
    pub action: &'a str,
    /// Why the name was refused.
    pub error: Option<&'a str>,
    /// What it makes is being made, and its buttons take no press.
    pub busy: bool,
}

impl NameCard<'_> {
    pub fn field_key(key: &str) -> String {
        format!("{key}.name")
    }

    /// The card around `input`, whose edits are the caller's, with `name` the text in it.
    pub fn build<S: 'static>(
        self,
        name: &str,
        input: TextInput,
        submit: impl Fn(&mut S, &mut Tx) + 'static,
        cancel: impl Fn(&mut S, &mut Tx) + 'static,
        t: &Tokens,
    ) -> El {
        let key = self.key;
        let field_key = Self::field_key(key);
        let submit = Rc::new(move |s: &mut S, tx: &mut Tx| {
            tx.focus(field_key.clone(), true);
            submit(s, tx);
        });
        let cancel = Rc::new(cancel);
        let (submitted, escaped) = (submit.clone(), cancel.clone());
        let input = input
            .key(Self::field_key(key))
            .label(self.label)
            .placeholder(self.placeholder)
            .on_submit(move |s: &mut S, tx: &mut Tx| submitted(s, tx))
            .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                let escape = ev.key == Key::Escape;
                if escape {
                    escaped(s, tx);
                }
                escape
            });
        let field = El::from(line_box(
            input,
            FieldState::failed_if(self.error.is_some()),
            t,
        ));
        let make = Button::new(self.action.to_owned())
            .look(Look::Primary)
            .size(Size::Compact)
            .disabled(self.busy)
            .on_press_tx(move |s: &mut S, tx: &mut Tx| submit(s, tx))
            .build(t);
        let cancel = Button::new("Cancel")
            .look(Look::Plain)
            .size(Size::Compact)
            .disabled(self.busy)
            .on_press_tx(move |s: &mut S, tx: &mut Tx| cancel(s, tx))
            .build(t);
        let mut card = Card::new(key)
            .standing(Standing::Lifted)
            .push(words("Name", Type::Small, t.text_secondary).single_line())
            .push(
                Inline::spaced(Apart::Normal)
                    .w_full()
                    .child(monogram(name, MonogramSize::Small, t))
                    .child(field.grow(1.0).min_w(0.0)),
            );
        if let Some(why) = self.error {
            card = card.push(
                words(why.to_owned(), Type::Small, t.error)
                    .key(format!("{key}.make.error"))
                    .role("alert"),
            );
        }
        card.push(
            Inline::spaced(Apart::Small)
                .child(El::from(make).key(format!("{key}.make")))
                .child(El::from(cancel).key(format!("{key}.cancel"))),
        )
        .build(t)
    }
}
