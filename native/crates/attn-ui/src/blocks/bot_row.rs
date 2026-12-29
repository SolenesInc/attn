use rune::El;

use super::{BotSigns, MonogramSize, PictureOn, monogram_at_work};
use crate::Tokens;
use crate::system::{ListRow, Type, words};

/// A bot's row in a list: its picture, which shows whether it works or something runs for it, its
/// name and the time of its last message over that message, and what waits for the person at the
/// end.
pub struct BotRow<'a> {
    pub key: String,
    pub name: &'a str,
    /// The line under its name, such as the last thing it said.
    pub subtitle: Option<&'a str>,
    /// When it said that, as the row writes it.
    pub time: Option<String>,
    pub signs: BotSigns,
    /// Its chat is the one on screen.
    pub in_view: bool,
    /// The list's keyboard cursor is on it.
    pub at_cursor: bool,
    /// It is a row of a list that holds the keyboard itself.
    pub in_list: bool,
}

impl BotRow<'_> {
    /// What a screen reader says after the row's name.
    fn spoken(&self) -> String {
        match self.in_view {
            true => format!("selected, {}", self.signs.spoken()),
            false => self.signs.spoken(),
        }
    }

    /// The row, whose press is the caller's.
    pub fn build(self, t: &Tokens) -> El {
        let (at_work, spoken) = (self.signs.at_work(), self.spoken());
        let calls = self.signs.calls();
        let (kind, subtitle_ink) = match calls.is_some() {
            true => (Type::Name, t.text_secondary),
            false => (Type::Body, t.text_tertiary),
        };
        let one_line = |said: String, kind, ink| words(said, kind, ink).single_line().truncate();
        let mut line = ListRow::new(self.key.as_str(), format!("Open {}", self.name))
            .role("listitem")
            .title_el(one_line(self.name.to_owned(), kind, t.text_primary).shrink())
            .in_view(self.in_view)
            .cursor(self.at_cursor);
        if self.in_list {
            line = line.unfocusable();
        }
        let size = MonogramSize::Regular;
        let picture = monogram_at_work(self.name, size, at_work, PictureOn::Row(line.ground(t)), t);
        line = line.picture(picture);
        if let Some(time) = self.time {
            let time = words(time, Type::Small, t.text_tertiary).single_line();
            line = line.aside(time.key(format!("{}.time", self.key)));
        }
        line = line.subtitle_el(one_line(
            self.subtitle.unwrap_or_default().to_owned(),
            Type::Small,
            subtitle_ink,
        ));
        if let Some(mark) = self.signs.state_mark(t) {
            line = line.subtitle_aside(mark.key(format!("{}.state", self.key)));
        }
        if let Some(calls) = calls {
            line = line.subtitle_aside(calls.mark(t));
        }
        line.build(t).a11y_value(spoken)
    }
}
