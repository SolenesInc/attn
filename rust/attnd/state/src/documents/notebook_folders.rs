#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotebookFolder {
    pub id: String,
    pub key: String,
    pub name: String,
    pub home_path: String,
    /// When the home first listed the folder. An outpost whose copy is of another epoch starts over.
    pub epoch: String,
    pub profiles: Vec<String>,
}
