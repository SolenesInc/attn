/// Where a seed is planted from, which picks its bed.
#[derive(Debug, Clone, Default)]
pub struct PlantedFrom {
    pub profile_id: String,
    pub bed: String,
    pub part_of: String,
    pub session: String,
    pub directory: String,
}
