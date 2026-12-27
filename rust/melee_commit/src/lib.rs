//! Which build this is, from git (build.rs). A crate of its own because the digest changes with every edit anywhere, and
//! the paths with every worktree: the crates that use them would be compiled again each time.

/// The commit's short hash.
pub fn id() -> &'static str {
    env!("MELEE_GIT_HASH")
}

/// The worktree's directory, or the branch.
pub fn place() -> &'static str {
    env!("MELEE_GIT_WHERE")
}

/// The checkout it was built in.
pub fn checkout() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../..")
}

/// Empty for a clean build, else a digest of the uncommitted changes (16 hex digits).
pub fn dirty() -> &'static str {
    env!("MELEE_GIT_DIRTY")
}

/// "" for a clean build, "+dirty:<digest>" when it was built with uncommitted changes (for titles, logs, replay metadata).
pub fn dirty_suffix() -> &'static str {
    if dirty().is_empty() {
        ""
    } else {
        concat!("+dirty:", env!("MELEE_GIT_DIRTY"))
    }
}
