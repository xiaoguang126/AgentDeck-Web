use crate::config::Project;
use std::path::PathBuf;

pub fn expand_home(value: &str) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(value)
}

/// The per-issue workspace directory, from `workspace.root` in WORKFLOW.md.
pub fn workspace_dir(project: &Project, identifier: &str) -> PathBuf {
    let workflow = std::path::Path::new(&project.workflow_path);
    let root = crate::workflow_edit::workspace_root(workflow)
        .map(|root| {
            let expanded = expand_home(root.trim());
            if expanded.is_absolute() {
                expanded
            } else {
                workflow
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."))
                    .join(expanded)
            }
        })
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_default()
                .join("AgentDeck")
                .join("workspaces")
                .join(&project.id)
        });
    root.join(identifier)
}
