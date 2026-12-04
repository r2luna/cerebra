//! The admin's "Architecture" page: the application's procedures, actions and queries, grouped
//! by Cerebra domain, read from Cerebra's registry, the data `cerebra:show --json` prints.

use std::collections::BTreeMap;

use cerebra::StepKind;
use cerebra::registry;
use laravel::inertia::{self, Page, props};
use serde::Serialize;

/// One domain and what it holds.
#[derive(Debug, Default, Serialize)]
pub struct Domain {
    pub name: String,
    pub procedures: Vec<Procedure>,
    pub actions: Vec<Item>,
    pub queries: Vec<Item>,
}

#[derive(Debug, Serialize)]
pub struct Procedure {
    pub name: String,
    pub module: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Serialize)]
pub struct Step {
    pub name: String,
    /// `action`, `queued` or `procedure`.
    pub kind: &'static str,
    pub conditional: bool,
}

#[derive(Debug, Serialize)]
pub struct Item {
    pub name: String,
    pub module: String,
    pub queued: bool,
}

pub async fn show() -> Page {
    inertia::render("admin/Architecture", props! { domains => domains() })
}

/// The domain of the module `module`, which holds an item of the kind whose directory is
/// `directory`: the module before that directory, as Cerebra's generators write it with
/// `CEREBRA_USE_DOMAINS=true` and no root.
fn domain_of(module: &str, directory: &str) -> String {
    let segments: Vec<&str> = module.split("::").collect();
    segments
        .iter()
        .rposition(|segment| *segment == directory)
        .and_then(|index| index.checked_sub(1))
        .filter(|before| *before > 0)
        .map_or_else(String::new, |before| segments[before].to_owned())
}

fn module_of(path: &str) -> &str {
    path.rsplit_once("::").map_or("", |(module, _)| module)
}

fn last(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// Every domain of the registry, sorted by name, with items outside any domain under `""`.
#[must_use]
pub fn domains() -> Vec<Domain> {
    let mut grouped: BTreeMap<String, Domain> = BTreeMap::new();
    for procedure in registry::procedures() {
        let name = domain_of(procedure.module, "procedures");
        grouped
            .entry(name.clone())
            .or_insert_with(|| Domain {
                name,
                ..Domain::default()
            })
            .procedures
            .push(Procedure {
                name: procedure.name.to_owned(),
                module: procedure.module.to_owned(),
                steps: (procedure.steps)()
                    .into_iter()
                    .map(|step| Step {
                        name: last(step.name).to_owned(),
                        kind: match step.kind {
                            StepKind::Action => "action",
                            StepKind::Queued => "queued",
                            StepKind::Procedure => "procedure",
                        },
                        conditional: step.conditional,
                    })
                    .collect(),
            });
    }
    for action in registry::actions() {
        let module = module_of(action.path);
        let name = domain_of(module, "actions");
        grouped
            .entry(name.clone())
            .or_insert_with(|| Domain {
                name,
                ..Domain::default()
            })
            .actions
            .push(Item {
                name: action.name.to_owned(),
                module: module.to_owned(),
                queued: action.queued.is_some(),
            });
    }
    for query in registry::queries() {
        let module = module_of(query.path);
        let name = domain_of(module, "queries");
        grouped
            .entry(name.clone())
            .or_insert_with(|| Domain {
                name,
                ..Domain::default()
            })
            .queries
            .push(Item {
                name: query.name.to_owned(),
                module: module.to_owned(),
                queued: false,
            });
    }
    grouped.into_values().collect()
}
