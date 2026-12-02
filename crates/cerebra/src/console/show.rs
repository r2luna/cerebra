//! `cerebra:show`: PHP Brain's `Printer` and `BrainMap`, read from the registry (ADR 0007 D3).

use crate::StepKind;
use crate::registry::{self, FieldInfo, StepInfo};

const DOMAIN: &str = "#6C7280";
const FLOW: &str = "blue";
const ACTION: &str = "yellow";
const QUERY: &str = "green";
const SENSITIVE: &str = "red";

/// Which items to print.
#[derive(Debug, Default, Clone)]
pub(crate) struct Only {
    pub(crate) workflows: bool,
    pub(crate) actions: bool,
    pub(crate) queries: bool,
}

impl Only {
    const fn any(&self) -> bool {
        self.workflows || self.actions || self.queries
    }
}

/// What to print, and how.
#[derive(Debug, Default, Clone)]
pub(crate) struct Options {
    pub(crate) only: Only,
    pub(crate) filter: Option<String>,
    pub(crate) domain: Option<String>,
    /// `-v` prints workflows' steps, `-vv` also the payloads' fields.
    pub(crate) verbosity: u8,
    pub(crate) use_domains: bool,
    pub(crate) width: usize,
}

/// One step of a workflow, its nested workflow's steps included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) name: String,
    pub(crate) kind: StepKind,
    pub(crate) conditional: bool,
    pub(crate) steps: Vec<Self>,
}

/// A workflow, an action or a query, as printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) kind: ItemKind,
    pub(crate) name: String,
    pub(crate) markers: Vec<&'static str>,
    pub(crate) steps: Vec<Step>,
    pub(crate) fields: Vec<FieldInfo>,
}

/// The kind of an [`Item`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Workflow,
    Action,
    Query,
}

/// A domain and its items, workflows first, then actions, then queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Domain {
    pub(crate) name: String,
    pub(crate) items: Vec<Item>,
}

/// The domain of an item defined in `module`: the module before its `workflows`, `actions` or
/// `queries` directory, unless that is the crate or the configured root.
pub(crate) fn domain_of(module: &str, root: Option<&str>) -> String {
    let segments: Vec<&str> = module.split("::").collect();
    let Some(index) = segments
        .iter()
        .position(|segment| ["workflows", "actions", "queries"].contains(segment))
    else {
        return String::new();
    };
    // The root, as the generators name its module: renamed `<name>_app` when it would shadow
    // a crate (ADR 0007 D2).
    let root_last = root.and_then(|root| root.rsplit('/').next()).unwrap_or_default();
    let is_root = |segment: &str| segment == root_last || segment.strip_suffix("_app") == Some(root_last);
    match index.checked_sub(1).map(|before| (before, segments[before])) {
        Some((before, segment)) if before > 0 && !is_root(segment) => segment.to_owned(),
        _ => String::new(),
    }
}

/// The last segment of a path.
fn short(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn fields(fields: fn() -> Option<&'static [FieldInfo]>) -> Vec<FieldInfo> {
    fields().map(<[FieldInfo]>::to_vec).unwrap_or_default()
}

/// The steps of a registered workflow, nested workflows expanded (a workflow listed in its own
/// steps isn't expanded again).
fn steps(steps: &[StepInfo], seen: &mut Vec<&'static str>) -> Vec<Step> {
    steps
        .iter()
        .map(|step| {
            let nested = (step.kind == StepKind::Workflow && !seen.contains(&step.name))
                .then(|| {
                    registry::workflows()
                        .into_iter()
                        .find(|workflow| workflow.path == step.name)
                })
                .flatten();
            let steps = nested.map_or_else(Vec::new, |workflow| {
                seen.push(workflow.path);
                let expanded = self::steps(&(workflow.steps)(), seen);
                seen.pop();
                expanded
            });
            Step {
                name: nested
                    .map_or_else(|| short(step.name), |workflow| workflow.name)
                    .to_owned(),
                kind: step.kind,
                conditional: step.conditional,
                steps,
            }
        })
        .collect()
}

/// Every registered item by domain, domains sorted, the items of a domain in registry order.
pub(crate) fn map(root: Option<&str>) -> Vec<Domain> {
    let mut domains: Vec<Domain> = Vec::new();
    let mut add = |module: &str, item: Item| {
        let name = domain_of(module, root);
        match domains.iter_mut().find(|domain| domain.name == name) {
            Some(domain) => domain.items.push(item),
            None => domains.push(Domain {
                name,
                items: vec![item],
            }),
        }
    };
    for workflow in registry::workflows() {
        let mut markers = Vec::new();
        if workflow.durable {
            markers.push("durable");
        }
        if workflow.job.is_some() {
            markers.push("queued");
        }
        let mut seen = vec![workflow.path];
        add(
            workflow.module,
            Item {
                kind: ItemKind::Workflow,
                name: workflow.name.to_owned(),
                markers,
                steps: steps(&(workflow.steps)(), &mut seen),
                fields: fields(workflow.fields),
            },
        );
    }
    for action in registry::actions() {
        let mut markers = Vec::new();
        if action.queued.is_some() {
            markers.push("queued");
        }
        if action.conditional {
            markers.push("run_if");
        }
        let module = action.path.rsplit_once("::").map_or("", |(module, _)| module);
        add(
            module,
            Item {
                kind: ItemKind::Action,
                name: action.name.to_owned(),
                markers,
                steps: Vec::new(),
                fields: fields(action.fields),
            },
        );
    }
    for query in registry::queries() {
        let module = query.path.rsplit_once("::").map_or("", |(module, _)| module);
        add(
            module,
            Item {
                kind: ItemKind::Query,
                name: query.name.to_owned(),
                markers: Vec::new(),
                steps: Vec::new(),
                fields: query
                    .arguments
                    .iter()
                    .map(|(name, ty)| FieldInfo {
                        name,
                        ty,
                        sensitive: false,
                        optional: false,
                    })
                    .collect(),
            },
        );
    }
    domains.sort_by(|a, b| a.name.cmp(&b.name));
    for domain in &mut domains {
        domain.items.sort_by_key(|item| match item.kind {
            ItemKind::Workflow => 0,
            ItemKind::Action => 1,
            ItemKind::Query => 2,
        });
    }
    domains
}

fn matches(filter: Option<&str>, name: &str) -> bool {
    filter.is_none_or(|filter| name.to_lowercase().contains(&filter.to_lowercase()))
}

/// The item as printed under `options`, or `None` when it is filtered out. A workflow whose name
/// doesn't match is kept with its matching steps (Brain's `filterElement`).
fn filtered(item: &Item, options: &Options) -> Option<Item> {
    let wanted = match item.kind {
        ItemKind::Workflow => options.only.workflows,
        ItemKind::Action => options.only.actions,
        ItemKind::Query => options.only.queries,
    };
    if options.only.any() && !wanted {
        return None;
    }
    let filter = options.filter.as_deref();
    if matches(filter, &item.name) {
        return Some(item.clone());
    }
    let steps: Vec<Step> = item
        .steps
        .iter()
        .filter(|step| matches(filter, &step.name))
        .cloned()
        .collect();
    (item.kind == ItemKind::Workflow && !steps.is_empty()).then(|| Item { steps, ..item.clone() })
}

fn dots(width: usize, used: usize) -> String {
    "·".repeat(width.saturating_sub(used))
}

fn markers(markers: &[&str]) -> String {
    markers.iter().fold(String::new(), |mut text, marker| {
        text.push(' ');
        text.push_str(marker);
        text
    })
}

/// Every line `cerebra:show` prints, with console markup, or `None` when nothing is registered
/// (Brain's "The brain map is empty").
pub(crate) fn lines(map: &[Domain], options: &Options) -> Option<Vec<String>> {
    if map.iter().all(|domain| domain.items.is_empty()) {
        return None;
    }
    let mut lines = Vec::new();
    let domain_filter = options.domain.as_deref();
    for domain in map {
        if domain_filter.is_some_and(|filter| !domain.name.to_lowercase().contains(&filter.to_lowercase())) {
            continue;
        }
        let items: Vec<Item> = domain.items.iter().filter_map(|item| filtered(item, options)).collect();
        if items.is_empty() {
            continue;
        }
        if options.use_domains {
            let label = if domain.name.is_empty() {
                "(NO DOMAIN)".to_owned()
            } else {
                domain.name.replace('_', " ").to_uppercase()
            };
            lines.push(format!("  <fg={DOMAIN};options=bold>{label}</>"));
        }
        let last = items.len() - 1;
        for (index, item) in items.iter().enumerate() {
            item_lines(&mut lines, item, index == last, options);
        }
        if lines.last().is_some_and(|line| !line.is_empty()) {
            lines.push(String::new());
        }
    }
    Some(lines)
}

fn item_lines(lines: &mut Vec<String>, item: &Item, last: bool, options: &Options) {
    let (prefix, child, prefix_width) = if options.use_domains {
        let (connector, continuation) = if last {
            ("└── ", "    ")
        } else {
            ("├── ", "│   ")
        };
        (
            format!("  <fg={DOMAIN}>{connector}</>"),
            format!("  <fg={DOMAIN}>{continuation}</>"),
            6,
        )
    } else {
        (String::new(), String::new(), 0)
    };
    let (label, color) = match item.kind {
        ItemKind::Workflow => ("FLOW", FLOW),
        ItemKind::Action => ("ACTN", ACTION),
        ItemKind::Query => ("QERY", QUERY),
    };
    let status = markers(&item.markers);
    let used = prefix_width + 4 + 2 + item.name.chars().count() + 1 + status.chars().count();
    lines.push(format!(
        "{prefix}<fg={color};options=bold>{label}</>  <fg=white>{}</><fg={DOMAIN}> {}{status}</>",
        escape(&item.name),
        dots(options.width, used)
    ));
    // Every step of a workflow shares its payload: its fields are listed once, under it.
    if options.verbosity >= 2 {
        field_lines(lines, &item.fields, &child, 9);
    }
    let show_steps = options.verbosity >= 1 || (options.only.any() && options.filter.is_some());
    if item.kind == ItemKind::Workflow && show_steps {
        step_lines(lines, &item.steps, &child, prefix_width, options);
    }
}

const NESTED_COLUMN: usize = 7;

fn step_lines(lines: &mut Vec<String>, steps: &[Step], parent: &str, parent_width: usize, options: &Options) {
    let last = steps.len().saturating_sub(1);
    let indent = " ".repeat(NESTED_COLUMN);
    for (index, step) in steps.iter().enumerate() {
        let is_last = index == last;
        let connector = if is_last { "└── " } else { "├── " };
        let (letter, color) = match step.kind {
            StepKind::Workflow => ("W", FLOW),
            StepKind::Action | StepKind::Queued => ("A", ACTION),
        };
        let mut markers = Vec::new();
        if step.kind == StepKind::Queued {
            markers.push("queued");
        }
        if step.conditional {
            markers.push("run_if");
        }
        let status = self::markers(&markers);
        let position = format!("{}. ", index + 1);
        let used = parent_width + NESTED_COLUMN + 4 + position.len() + 2 + step.name.chars().count() + 1 + status.len();
        lines.push(format!(
            "{parent}{indent}<fg={DOMAIN}>{connector}</><fg=white>{position}</><fg={color};options=bold>{letter}</> <fg=white>{}</><fg={DOMAIN}> {}{status}</>",
            escape(&step.name),
            dots(options.width, used)
        ));
        let continuation = if is_last {
            "    ".to_owned()
        } else {
            format!("<fg={DOMAIN}>│</>   ")
        };
        let child = format!("{parent}{indent}{continuation}");
        step_lines(lines, &step.steps, &child, parent_width + NESTED_COLUMN + 4, options);
    }
}

/// The payload's fields, Brain's properties: `→ name: type`, and `[sensitive]`.
fn field_lines(lines: &mut Vec<String>, fields: &[FieldInfo], parent: &str, indent: usize) {
    let indent = " ".repeat(indent);
    for field in fields {
        let sensitive = if field.sensitive {
            format!(" <fg={SENSITIVE}>[sensitive]</>")
        } else {
            String::new()
        };
        lines.push(format!(
            "{parent}{indent}<fg=white>→ {}</><fg={DOMAIN}>: {}</>{sensitive}",
            escape(field.name),
            escape(&field.ty.replace(' ', ""))
        ));
    }
}

fn escape(text: &str) -> String {
    laravel::console::escape_markup(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_is_the_module_before_the_kind_directory() {
        assert_eq!(
            domain_of("app::cerebra::billing::workflows::checkout", Some("cerebra")),
            "billing"
        );
        assert_eq!(domain_of("app::cerebra::workflows::checkout", Some("cerebra")), "");
        assert_eq!(domain_of("app::logic::workflows::x", Some("app/logic")), "");
        assert_eq!(domain_of("app::workflows::x", None), "", "the crate isn't a domain");
        assert_eq!(domain_of("app::billing::actions::x", None), "billing");
        assert_eq!(
            domain_of("app::elsewhere::x", Some("cerebra")),
            "",
            "outside the layout"
        );
    }

    fn item(kind: ItemKind, name: &str, markers: Vec<&'static str>, steps: Vec<Step>) -> Item {
        Item {
            kind,
            name: name.to_owned(),
            markers,
            steps,
            fields: vec![FieldInfo {
                name: "token",
                ty: "SensitiveString",
                sensitive: true,
                optional: false,
            }],
        }
    }

    fn sample() -> Vec<Domain> {
        let step = |name: &str, kind, steps| Step {
            name: name.to_owned(),
            kind,
            conditional: name == "charge",
            steps,
        };
        vec![
            Domain {
                name: String::new(),
                items: vec![item(ItemKind::Action, "audit", vec![], vec![])],
            },
            Domain {
                name: "billing_ops".to_owned(),
                items: vec![
                    item(
                        ItemKind::Workflow,
                        "Checkout",
                        vec!["durable"],
                        vec![
                            step("charge", StepKind::Action, vec![]),
                            step(
                                "Receipt",
                                StepKind::Workflow,
                                vec![step("mail", StepKind::Queued, vec![])],
                            ),
                        ],
                    ),
                    item(ItemKind::Query, "totals", vec![], vec![]),
                ],
            },
        ]
    }

    /// The lines without their markup tags (the sample has no escaped `<`).
    fn plain(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                let mut text = String::new();
                let mut in_tag = false;
                for character in line.chars() {
                    match character {
                        '<' => in_tag = true,
                        '>' if in_tag => in_tag = false,
                        _ if !in_tag => text.push(character),
                        _ => {}
                    }
                }
                text
            })
            .collect()
    }

    #[test]
    fn brain_s_lines_with_domains_and_steps() {
        let options = Options {
            verbosity: 2,
            use_domains: true,
            width: 50,
            ..Options::default()
        };
        let lines = plain(&lines(&sample(), &options).unwrap());
        assert_eq!(
            lines,
            [
                "  (NO DOMAIN)",
                "  └── ACTN  audit ································",
                "               → token: SensitiveString [sensitive]",
                "",
                "  BILLING OPS",
                "  ├── FLOW  Checkout ····················· durable",
                "  │            → token: SensitiveString [sensitive]",
                "  │          ├── 1. A charge ·············· run_if",
                "  │          └── 2. W Receipt ····················",
                "  │                     └── 1. A mail ····· queued",
                "  └── QERY  totals ·······························",
                "               → token: SensitiveString [sensitive]",
                "",
            ]
        );
    }

    #[test]
    fn brain_s_lines_without_domains() {
        let options = Options {
            width: 30,
            ..Options::default()
        };
        let lines = plain(&lines(&sample(), &options).unwrap());
        for line in lines.iter().filter(|line| !line.is_empty()) {
            assert_eq!(line.chars().count(), 30, "filled to the width: {line}");
        }
        assert_eq!(
            lines,
            [
                "ACTN  audit ··················",
                "",
                "FLOW  Checkout ······· durable",
                "QERY  totals ·················",
                "",
            ]
        );
        assert_eq!(super::lines(&[], &options), None, "Brain's \"The brain map is empty\"");
    }
}
