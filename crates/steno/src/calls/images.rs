//! The images of whiteboards, for windows and files. They are megabytes, so nobody who works on a Call loads them: whoever needs
//! one asks here, on a thread that can wait.
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};
use steno_board::Drawing;
use steno_store::{CallId, Store};

/// Has nothing until the store is open.
#[derive(Clone, Default)]
pub struct Images(Arc<Mutex<Option<Store>>>);

impl Images {
    pub fn read_from(&self, store: Option<Store>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = store;
    }

    /// The drawing with its images in it, or with `only` one of them. What is nowhere stays out.
    pub fn put_into(&self, call: CallId, drawing: &Drawing, only: Option<&str>) -> Drawing {
        let mut whole = drawing.clone();
        let store = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(store) = &*store else { return whole };
        let read = |id: &str| serde_json::from_str::<Value>(&store.image(call, id).ok()??).ok();
        let images: Vec<_> = drawing
            .missing_files()
            .into_iter()
            .filter(|id| only.is_none_or(|only| only == *id))
            .filter_map(read)
            .map(Arc::new)
            .collect();
        whole.add_files(images);
        whole
    }
}
