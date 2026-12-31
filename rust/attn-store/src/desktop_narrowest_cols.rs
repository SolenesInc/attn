use attn_garden::profiles::Desktop;
use attn_protocol::ProfileErrorCode;
use rusqlite::params;

use crate::error::Result;
use crate::profiles::{Arranging, refused};
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    /// 0 cols follow the home's `narrowest_tile_cols`.
    pub(crate) async fn set_desktop_narrowest_cols(&self, id: &str, cols: i64) -> Result<Desktop> {
        if cols < 0 {
            let reason = format!(
                "narrowest width {cols} for desktop {id} is negative; send a width in cols, or 0 to follow the home's narrowest_tile_cols"
            );
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        let set = move |at: &Arranging, desktop: &mut Desktop| {
            desktop.narrowest_cols = cols;
            at.tx.exec(
                "UPDATE desktops SET narrowest_cols = ? WHERE id = ?",
                params![cols, desktop.id],
            )?;
            Ok(())
        };
        self.0.edit_desktop_row(id, set).await
    }
}
