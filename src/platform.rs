//! Words that differ between a Mac and Windows, for messages shared by both.

/// What the app calls the computer it runs on.
pub const THIS_COMPUTER: &str = if cfg!(any(windows, feature = "fluent-preview")) { "this PC" } else { "this Mac" };

/// The keys that take the keyboard and mouse back from the server, as each system writes them.
pub const RELEASE_KEYS: &str = if cfg!(any(windows, feature = "fluent-preview")) { "Ctrl+Alt+Shift" } else { "left Control-Option-Shift" };
