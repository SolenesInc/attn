use attn_asks::homemove;

pub fn moved_home_path(root: &str, id: &str) -> String {
    format!("{}/moved-home.json", homemove::dir(root, id))
}
