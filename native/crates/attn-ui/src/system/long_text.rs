use std::ops::{Deref, DerefMut};

use rune::TextEdit;

/// The text of a field a person can drag taller, with the height they dragged it to: a draft
/// that is copied or kept takes its height along.
#[derive(Clone, Debug, Default, Hash, PartialEq)]
pub struct LongText {
    edit: TextEdit,
    height: Option<Points>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq)]
struct Points(u32);

impl LongText {
    pub fn new(text: impl Into<String>) -> LongText {
        TextEdit::new(text).into()
    }

    pub fn into_edit(self) -> TextEdit {
        self.edit
    }

    pub fn dragged_height(&self) -> Option<f32> {
        self.height.map(|Points(bits)| f32::from_bits(bits))
    }

    pub fn set_dragged_height(&mut self, height: Option<f32>) {
        self.height = height
            .filter(|h| h.is_finite())
            .map(|h| Points(h.to_bits()));
    }
}

impl From<TextEdit> for LongText {
    fn from(edit: TextEdit) -> LongText {
        LongText { edit, height: None }
    }
}

impl Deref for LongText {
    type Target = TextEdit;

    fn deref(&self) -> &TextEdit {
        &self.edit
    }
}

impl DerefMut for LongText {
    fn deref_mut(&mut self) -> &mut TextEdit {
        &mut self.edit
    }
}
