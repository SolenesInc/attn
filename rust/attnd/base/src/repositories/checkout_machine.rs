use attn_protocol::CheckoutInspection;

pub fn checkout_commit<'a>(inspection: &'a CheckoutInspection, name: &str) -> &'a str {
    let found = inspection
        .refs
        .iter()
        .find(|resolved| resolved.r#ref == name);
    found.map_or("", |resolved| &resolved.commit)
}
