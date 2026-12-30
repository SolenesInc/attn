//! The messages of a person that no agent read, back in the draft of their chat.

use attn_protocol::{ChatDraft, ChatDraftPicture, ChatPicture, ChatUnreadMessage};
use serde::{Deserialize, Serialize};

/// Each return begins a new range of generations. A save below it comes from an app that does not know of the return,
/// however many saves that app made since: a chat's draft is saved at most every 0.4 seconds, so a range lasts 4.8 days of
/// typing. The phone's protocol has 32 bits for the number, which are 2047 ranges.
const RANGE: i64 = 1 << 20;

/// What attn put into a chat's draft.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Returned {
    /// Every message that was ever put back, as attn can give one twice.
    ids: Vec<String>,
    /// The returns that no app has yet saved a draft with, the oldest first. The draft begins with their words.
    unsaved: Vec<Return>,
    /// What the draft holds behind them.
    written: Words,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Return {
    /// The generation of the first draft with the words.
    since: i64,
    /// The newest generation of a draft that an app wrote without knowing of them.
    unaware: i64,
    words: Words,
}

/// A message, whose text names its pictures by their number.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Words {
    text: String,
    pictures: Vec<ChatPicture>,
}

impl Returned {
    /// Puts the messages before what the person wrote, and gives the next draft with its generation. None when it had them
    /// all before.
    pub fn put_back(
        &mut self,
        messages: Vec<ChatUnreadMessage>,
        (generation, draft): (i64, Option<ChatDraft>),
    ) -> Option<(i64, ChatDraft)> {
        let new = messages
            .into_iter()
            .filter(|message| !self.ids.contains(&message.id));
        let new: Vec<_> = new.collect();
        if new.is_empty() {
            return None;
        }
        if self.unsaved.is_empty() {
            self.written = Words::from(draft);
        }
        self.ids
            .extend(new.iter().map(|message| message.id.clone()));
        let since = (generation / RANGE + 1) * RANGE;
        self.unsaved.push(Return {
            since,
            unaware: generation,
            words: Words::together(new.into_iter().map(Words::from).collect()),
        });
        Some((since, self.draft()))
    }

    /// The draft to keep, with its generation, for the one that an app saves over that of the kept generation. The error is
    /// the generation that a stale one has to pass.
    pub fn save(
        &mut self,
        kept: i64,
        (generation, draft): (i64, Option<ChatDraft>),
    ) -> Result<(i64, Option<ChatDraft>), i64> {
        if generation > kept {
            self.unsaved.clear();
            self.written = Words::default();
            return Ok((generation, draft));
        }
        let known = self.unsaved.iter().take_while(|at| at.since <= generation);
        let known = known.count();
        let Some(unknown) = self.unsaved.get_mut(known) else {
            return Err(kept);
        };
        if generation <= unknown.unaware {
            return Err(unknown.unaware);
        }
        unknown.unaware = generation;
        self.unsaved.drain(..known);
        self.written = Words::from(draft);
        Ok((kept + 1, Some(self.draft())))
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    fn draft(&self) -> ChatDraft {
        let returned = self.unsaved.iter().map(|at| at.words.clone());
        let all = returned.chain([self.written.clone()]).collect();
        Words::together(all).into()
    }
}

impl Words {
    /// Several messages as one, with every picture under its new number and named in the message that it came with.
    fn together(mut messages: Vec<Words>) -> Words {
        messages.retain(|message| !message.says_nothing());
        if messages.len() < 2 {
            return messages.pop().unwrap_or_default();
        }
        let mut pictures: Vec<ChatPicture> = Vec::new();
        let mut texts = Vec::new();
        for message in messages {
            let mut numbers = Vec::new();
            for picture in message.pictures {
                let held = pictures.iter().position(|held| held.id == picture.id);
                numbers.push(1 + held.unwrap_or(pictures.len()));
                if held.is_none() {
                    pictures.push(picture);
                }
            }
            texts.push(renumbered(&message.text, &numbers));
        }
        Words {
            text: texts.join("\n\n"),
            pictures,
        }
    }

    fn says_nothing(&self) -> bool {
        self.text.trim().is_empty() && self.pictures.is_empty()
    }
}

impl From<ChatUnreadMessage> for Words {
    fn from(message: ChatUnreadMessage) -> Words {
        Words {
            text: message.text,
            pictures: message.pictures.unwrap_or_default(),
        }
    }
}

impl From<Option<ChatDraft>> for Words {
    fn from(draft: Option<ChatDraft>) -> Words {
        let draft = draft.unwrap_or_default();
        let pictures = draft.pictures.into_iter().flatten();
        Words {
            text: draft.markdown.unwrap_or(draft.text),
            pictures: pictures.map(|at| at.picture).collect(),
        }
    }
}

impl From<Words> for ChatDraft {
    fn from(words: Words) -> ChatDraft {
        let pictures = (1..).zip(words.pictures);
        let pictures = pictures.map(|(number, picture)| ChatDraftPicture { number, picture });
        ChatDraft {
            markdown: Some(words.text),
            pictures: Some(pictures.collect()),
            ..ChatDraft::default()
        }
    }
}

/// The text with its names of pictures changed, outside code. Pictures that it does not name are named at its end.
fn renumbered(text: &str, numbers: &[usize]) -> String {
    let mut out = String::new();
    let mut unnamed: Vec<usize> = (1..=numbers.len()).collect();
    let mut rest = text;
    while let Some(at) = rest.find(['`', '[']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let code = rest.strip_prefix('`').and_then(|code| code.find('`'));
        let taken = match (code, picture_named(rest)) {
            (Some(end), _) => {
                out.push_str(&rest[..end + 2]);
                end + 2
            }
            (None, Some((number, len))) => {
                unnamed.retain(|unnamed| *unnamed != number);
                let number = numbers.get(number - 1).copied().unwrap_or(number);
                out.push_str(&name(number));
                len
            }
            (None, None) => {
                out.push_str(&rest[..1]);
                1
            }
        };
        rest = &rest[taken..];
    }
    out.push_str(rest);
    for number in unnamed {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&name(numbers[number - 1]));
    }
    out
}

fn name(number: usize) -> String {
    format!("[Picture {number}]")
}

/// The number of the picture that the text begins with the name of, and the length of the name.
fn picture_named(text: &str) -> Option<(usize, usize)> {
    let (number, after) = text.strip_prefix("[Picture ")?.split_once(']')?;
    let is_number = !number.starts_with('0') && number.bytes().all(|byte| byte.is_ascii_digit());
    let named = is_number && !after.starts_with('(');
    let number = named.then(|| number.parse().ok()).flatten()?;
    Some((number, text.len() - after.len()))
}
