use attn_harness::Error;
use attn_harness::chatlog::Chat as Log;
use attn_protocol::ChatPicture;

/// One part of a message as a harness takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Text(String),
    /// A picture's bytes in base64.
    Picture {
        media_type: String,
        data: String,
    },
}

/// What the person sent, for a harness that takes pictures: the words, then each picture, after its name when the words
/// call it by that name.
pub async fn blocks(log: &Log, text: &str, pictures: &[ChatPicture]) -> Result<Vec<Block>, Error> {
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(Block::Text(text.into()));
    }
    for (index, picture) in pictures.iter().enumerate() {
        let data = log.read_picture(&picture.id).await?;
        blocks.extend(called(text, index).map(|name| Block::Text(format!("[{name}]"))));
        blocks.push(Block::Picture {
            media_type: picture.media_type.clone(),
            data,
        });
    }
    Ok(blocks)
}

/// What the person sent, for a reader who takes only text: the words, then the file of each picture, by its name when the
/// words call it by that name.
pub fn written(log: &Log, text: &str, pictures: &[ChatPicture]) -> String {
    let words = (!text.is_empty()).then(|| text.to_string());
    let files = pictures.iter().enumerate().map(|(index, picture)| {
        let name = called(text, index).unwrap_or_else(|| "picture".into());
        format!("[{name}: {}]", log.picture_path(&picture.id))
    });
    words
        .into_iter()
        .chain(files)
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the words call the picture at that index in brackets, as the app's composer writes it, when they do.
fn called(text: &str, index: usize) -> Option<String> {
    let name = format!("Picture {}", index + 1);
    text.contains(&format!("[{name}]")).then_some(name)
}
