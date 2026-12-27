use attn_machine::analytics::{CLI_FIELDS, Fields, RUN_FIELDS, Stream, app_fields, sample_fields};

pub fn fields_of(stream: &str, name: &str) -> &'static Fields {
    match stream {
        Stream::APP => app_fields(name),
        Stream::CLI => CLI_FIELDS,
        Stream::SAMPLE => sample_fields(name),
        Stream::RUN => RUN_FIELDS,
        _ => &[],
    }
}
