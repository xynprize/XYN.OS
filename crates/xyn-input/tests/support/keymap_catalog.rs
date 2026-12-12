use xyn_input::{Action, ActionCatalog, ActionKind};

const ACTIONS: &[&str] = &[
    "route:project.undo",
    "route:transport.record",
    "view:transport.toggle",
    "view:project.save",
    "view:arrange",
    "view:channel-rack",
    "view:piano-roll",
    "view:plugin-picker",
    "view:mixer",
    "view:tool.mute",
    "route:project.save",
];

pub struct Catalog;

impl ActionCatalog for Catalog {
    fn lookup(&self, kind: ActionKind, name: &str) -> Option<Action> {
        let prefix = match kind {
            ActionKind::Route => "route:",
            ActionKind::View => "view:",
        };
        let id = ACTIONS
            .iter()
            .position(|action| action.strip_prefix(prefix) == Some(name))?;
        Some(Action {
            id: id as u32,
            label: name.into(),
            requires_arguments: kind == ActionKind::Route && name == "project.save",
        })
    }
}
