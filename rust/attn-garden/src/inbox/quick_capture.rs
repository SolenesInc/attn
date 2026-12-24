use attn_protocol::Attachment;
use attn_rt::golang::quote;
use attn_transcript::prompts::render_text;

pub fn quick_capture_text(message: &str, attachments: &[Attachment]) -> String {
    let files = file_lines(attachments);
    let values = [("message", message), ("files", &files)];
    render_text("session", "quick-capture", &values)
}

/// A line for each file, with how to read it.
pub fn file_lines(attachments: &[Attachment]) -> String {
    let lines = attachments.iter().map(|file| {
        let values = [
            ("name", &quote(&file.name)[..]),
            ("media_type", &file.media_type),
            ("bytes", &file.bytes.to_string()),
            ("attachment_id", &file.id),
        ];
        render_text("session", "quick-capture-file", &values) + "\n"
    });
    lines.collect()
}
