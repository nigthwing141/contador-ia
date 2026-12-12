pub mod routes;

use std::path::PathBuf;
use tracker_core::TrackerDb;

#[derive(Clone)]
pub struct AppState {
    pub db: TrackerDb,
    pub brain_dir: Option<PathBuf>,
}
