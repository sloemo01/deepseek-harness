//! Rust port of `packages/skill/skill-filesystem` (unit `u040b`).
//!
//! The provider discovers directory-bundle and flat Markdown skills from project,
//! custom, user, and bundled roots; parses YAML frontmatter with the source package's
//! exact acceptance and warning rules; reads through an optional host filesystem
//! service; and maintains bounded, stable filesystem invalidation without caching a
//! failed catalog as empty.

mod discovery;
mod frontmatter;
mod model;
mod paths;
mod provider;
mod watch;

pub use discovery::{
    discover_root, entry_from_fs, error_message, find_project_root, fs_list_dir,
    fs_read_error_message, has_error_code, is_absent_path_error, is_absent_skill_path_error,
    list_skill_root_entries, list_skill_root_entries_from_file_system,
    list_skill_root_entries_from_node, node_entry_kind, parse_skill_file, path_exists,
    path_exists_in_file_system, path_exists_in_node, read_skill_text,
    read_skill_text_from_file_system,
};
pub use frontmatter::{
    find_closing_frontmatter, frontmatter_boolean, optional_metadata, optional_string,
    parse_frontmatter, parse_invocation_policy, reject_legacy_invocation_key, string_field,
    validate_frontmatter_skill,
};
pub use model::*;
pub use paths::{
    RootWatchMode, canonicalize_watch_path, contained_segments, expand_home_path,
    is_absent_io_error, is_absent_skill_path_code, resolve_agents_home, resolve_dsh_home,
    resolve_path, resolve_root_watch_mode, same_watch_mode,
};
pub use provider::{
    FileSystemSkillProvider, FilesystemObservationPort, FilesystemPluginHandle,
    SkillFilesystemHost, SkillProviderRegistryPort, apply, assert_positive_integer,
    resolve_watch_config,
};
pub use watch::{
    SkillWatchManager, is_potential_skill_path, is_relevant_watch_event,
    mutation_tool_name_for_actor,
};

#[cfg(test)]
mod tests;
