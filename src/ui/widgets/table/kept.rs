//! What a table or log keeps of itself when a new `ui` makes the views anew (a source's value came,
//! a setting changed): a log's lines (the stream won't send them again: no reset comes, its filter
//! didn't change), a table's search and the row chosen and opened. The page keeps them in its
//! memory for the same reason (log.js, table.js `env.memory`). By widget, until taken back.
use std::any::Any;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn store() -> &'static Mutex<HashMap<String, Box<dyn Any + Send>>> {
	static STORE: OnceLock<Mutex<HashMap<String, Box<dyn Any + Send>>>> = OnceLock::new();
	STORE.get_or_init(Default::default)
}

/// Keeps `value` for the next view of widget `id`.
pub fn put<T: Any + Send>(id: &str, value: T) {
	if let Ok(mut m) = store().lock() {
		m.insert(id.to_owned(), Box::new(value));
	}
}

/// What was kept for widget `id`, once.
pub fn take<T: Any + Send>(id: &str) -> Option<T> {
	let boxed = store().lock().ok()?.remove(id)?;
	boxed.downcast::<T>().ok().map(|b| *b)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn kept_once_by_widget_and_by_what_it_is() {
		put("kept-test/a", 42u32);
		assert_eq!(take::<String>("kept-test/a"), None, "not a string");
		put("kept-test/a", 42u32);
		assert_eq!(take::<u32>("kept-test/a"), Some(42));
		assert_eq!(take::<u32>("kept-test/a"), None, "taken");
	}
}
