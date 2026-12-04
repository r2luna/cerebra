//! `cerebra:show`: PHP Brain's `Printer` and `BrainMap`, read from the registry (ADR 0007 D3).

use crate::StepKind;
use crate::registry::{self, FieldInfo, StepInfo};

const DOMAIN: &str = "#6C7280";
const PROC: &str = "blue";
const ACTION: &str = "yellow";
const QUERY: &str = "green";
const SENSITIVE: &str = "red";

/// Which items to print.
#[derive(Debug, Default, Clone)]
pub(crate) struct Only {
    pub(crate) procedures: bool,
    pub(crate) actions: bool,
    pub(crate) queries: bool,
}

impl Only {
    const fn any(&self) -> bool {
        self.procedures || self.actions || self.queries
    }
}

/// What to print, and how.
#[derive(Debug, Default, Clone)]
pub(crate) struct Options {
    pub(crate) only: Only,
    pub(crate) filter: Option<String>,
    pub(crate) domain: Option<String>,
    /// `-v` prints procedures' steps, `-vv` also the payloads' fields.
    pub(crate) verbosity: u8,
    pub(crate) use_domains: bool,
    pub(crate) width: usize,
}

/// One step of a procedure, its nested procedure's steps included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) name: String,
    pub(crate) kind: StepKind,
    pub(crate) conditional: bool,
    pub(crate) steps: Vec<Self>,
}

/// A procedure, an action or a query, as printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) kind: ItemKind,
    pub(crate) name: String,
    pub(crate) markers: Vec<&'static str>,
    pub(crate) steps: Vec<Step>,
    pub(crate) fields: Vec<FieldInfo>,
    /// The subdirectory it's grouped under, Brain's `group` (ADR 0009 D1).
    pub(crate) group: Option<String>,
}

/// The kind of an [`Item`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Procedure,
    Action,
    Query,
}

/// A domain and its items, procedures first, then actions, then queries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Domain {
    pub(crate) name: String,
    pub(crate) items: Vec<Item>,
}

impl ItemKind {
    /// The directory items of this kind live in.
    const fn directory(self) -> &'static str {
        match self {
            Self::Procedure => "procedures",
            Self::Action => "actions",
            Self::Query => "queries",
        }
    }
}

/// Where the kind directory of an item of `kind` is in `segments`: the last module named like
/// it, so a root or a domain named like another kind, such as `CEREBRA_ROOT=actions` above
/// `queries`, isn't taken for it (review minor).
fn kind_index(segments: &[&str], kind: ItemKind) -> Option<usize> {
    segments.iter().rposition(|segment| *segment == kind.directory())
}

/// The domain of an item of `kind` defined in `module`: the module before its kind directory,
/// unless that is the crate or the configured root.
pub(crate) fn domain_of(module: &str, kind: ItemKind, root: Option<&str>) -> String {
    let segments: Vec<&str> = module.split("::").collect();
    let Some(index) = kind_index(&segments, kind) else {
        return String::new();
    };
    // The root's last module, as the generators name it: a single root named like a crate the
    // generated code imports is renamed `<name>_app` (ADR 0007 D2), and only that one. A domain
    // `billing_app` under the root `billing` is a domain (ADR 0013 D3).
    let root_last = root.and_then(|root| root.rsplit('/').next()).unwrap_or_default();
    let renamed = root
        .filter(|root| !root.contains('/') && super::make::CLASHING.contains(root))
        .map(|root| format!("{root}_app"));
    let is_root = |segment: &str| segment == root_last || renamed.as_deref() == Some(segment);
    match index.checked_sub(1).map(|before| (before, segments[before])) {
        Some((before, segment)) if before > 0 && !is_root(segment) => segment.to_owned(),
        _ => String::new(),
    }
}

/// The group of an item named `name` defined in `module`: the modules between its `procedures`,
/// `actions` or `queries` directory and its own file, Brain's subdirectory (ADR 0009 D1). The
/// file is the last module when it is named after the item, as the generators write it, so
/// `actions/refunds/partial_refund.rs` is in `refunds`, and so is an item of `actions/refunds.rs`
/// that isn't named `refunds`.
pub(crate) fn group_of(module: &str, kind: ItemKind, name: &str) -> Option<String> {
    let segments: Vec<&str> = module.split("::").collect();
    let index = kind_index(&segments, kind)?;
    let mut rest = &segments[index + 1..];
    // An action that serves several payloads is listed as `name<Payload>` (ADR 0010 D4).
    let name = name.split('<').next().unwrap_or(name);
    let file = super::make::snake(name);
    if rest.last().is_some_and(|last| *last == file) {
        rest = &rest[..rest.len() - 1];
    }
    (!rest.is_empty()).then(|| rest.join("/"))
}

/// The last segment of a path.
fn short(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

fn fields(fields: fn() -> Option<&'static [FieldInfo]>) -> Vec<FieldInfo> {
    fields().map(<[FieldInfo]>::to_vec).unwrap_or_default()
}

/// The steps of a registered procedure, nested procedures expanded (a procedure listed in its own
/// steps isn't expanded again).
fn steps(steps: &[StepInfo], seen: &mut Vec<&'static str>) -> Vec<Step> {
    steps
        .iter()
        .map(|step| {
            let nested = (step.kind == StepKind::Procedure && !seen.contains(&step.name))
                .then(|| {
                    registry::procedures()
                        .into_iter()
                        .find(|procedure| procedure.path == step.name)
                })
                .flatten();
            let steps = nested.map_or_else(Vec::new, |procedure| {
                seen.push(procedure.path);
                let expanded = self::steps(&(procedure.steps)(), seen);
                seen.pop();
                expanded
            });
            Step {
                name: nested
                    .map_or_else(|| short(step.name), |procedure| procedure.name)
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
        let name = domain_of(module, item.kind, root);
        match domains.iter_mut().find(|domain| domain.name == name) {
            Some(domain) => domain.items.push(item),
            None => domains.push(Domain {
                name,
                items: vec![item],
            }),
        }
    };
    for procedure in registry::procedures() {
        let mut markers = Vec::new();
        if procedure.durable {
            markers.push("durable");
        }
        if procedure.job.is_some() {
            markers.push("queued");
        }
        let mut seen = vec![procedure.path];
        add(
            procedure.module,
            Item {
                kind: ItemKind::Procedure,
                name: procedure.name.to_owned(),
                markers,
                steps: steps(&(procedure.steps)(), &mut seen),
                fields: fields(procedure.fields),
                group: group_of(procedure.module, ItemKind::Procedure, procedure.name),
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
                group: group_of(module, ItemKind::Action, action.name),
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
                group: group_of(module, ItemKind::Query, query.name),
                fields: query
                    .arguments
                    .iter()
                    .map(|(name, ty)| FieldInfo {
                        name,
                        ty,
                        sensitive: false,
                        optional: false,
                        model: None,
                    })
                    .collect(),
            },
        );
    }
    domains.sort_by(|a, b| a.name.cmp(&b.name));
    for domain in &mut domains {
        domain.items.sort_by_key(|item| match item.kind {
            ItemKind::Procedure => 0,
            ItemKind::Action => 1,
            ItemKind::Query => 2,
        });
    }
    domains
}

fn matches(filter: Option<&str>, name: &str) -> bool {
    filter.is_none_or(|filter| name.to_lowercase().contains(&filter.to_lowercase()))
}

/// The item as printed under `options`, or `None` when it is filtered out. A procedure whose name
/// doesn't match is kept with its matching steps (Brain's `filterElement`).
fn filtered(item: &Item, options: &Options) -> Option<Item> {
    let wanted = match item.kind {
        ItemKind::Procedure => options.only.procedures,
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
    (item.kind == ItemKind::Procedure && !steps.is_empty()).then(|| Item { steps, ..item.clone() })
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
        grouped_lines(&mut lines, items, options);
        blank(&mut lines);
    }
    Some(lines)
}

/// A blank line, unless the last one is blank already (Brain's `addNewLine`).
fn blank(lines: &mut Vec<String>) {
    if lines.last().is_some_and(|line| !line.is_empty()) {
        lines.push(String::new());
    }
}

/// A domain's items: those without a group first, then each group under its label, as a tree
/// (Brain's `renderGroupedItems`). Groups are sorted by name.
fn grouped_lines(lines: &mut Vec<String>, items: Vec<Item>, options: &Options) {
    let mut ungrouped = Vec::new();
    let mut groups: std::collections::BTreeMap<String, Vec<Item>> = std::collections::BTreeMap::new();
    for item in items {
        match item.group.clone() {
            Some(group) => groups.entry(group).or_default().push(item),
            None => ungrouped.push(item),
        }
    }
    list_lines(lines, &ungrouped, groups.is_empty(), options.use_domains, options);
    if !ungrouped.is_empty() && !groups.is_empty() {
        blank(lines);
    }
    let indent = if options.use_domains { "  " } else { "" };
    let count = groups.len();
    for (index, (group, items)) in groups.iter().enumerate() {
        let label = escape(&group.replace('_', " ").to_uppercase());
        lines.push(format!("{indent}<fg={DOMAIN};options=bold>{label}</>"));
        list_lines(lines, items, true, true, options);
        if index + 1 < count {
            blank(lines);
        }
    }
}

/// Items one after the other; the last closes the tree when `close` (Brain's `renderItemList`).
fn list_lines(lines: &mut Vec<String>, items: &[Item], close: bool, tree: bool, options: &Options) {
    let last = items.len().saturating_sub(1);
    for (index, item) in items.iter().enumerate() {
        item_lines(lines, item, close && index == last, tree, options);
    }
}

fn item_lines(lines: &mut Vec<String>, item: &Item, last: bool, tree: bool, options: &Options) {
    let (prefix, child, prefix_width) = if tree {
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
        ItemKind::Procedure => ("PROC", PROC),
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
    // Every step of a procedure shares its payload: its fields are listed once, under it.
    if options.verbosity >= 2 {
        field_lines(lines, &item.fields, &child, 9);
    }
    let show_steps = options.verbosity >= 1 || (options.only.any() && options.filter.is_some());
    if item.kind == ItemKind::Procedure && show_steps {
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
            StepKind::Procedure => ("P", PROC),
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
            domain_of(
                "app::cerebra::billing::procedures::checkout",
                ItemKind::Procedure,
                Some("cerebra")
            ),
            "billing"
        );
        assert_eq!(
            domain_of(
                "app::cerebra::procedures::checkout",
                ItemKind::Procedure,
                Some("cerebra")
            ),
            ""
        );
        assert_eq!(
            domain_of("app::logic::procedures::x", ItemKind::Procedure, Some("app/logic")),
            ""
        );
        assert_eq!(
            domain_of("app::procedures::x", ItemKind::Procedure, None),
            "",
            "the crate isn't a domain"
        );
        assert_eq!(domain_of("app::billing::actions::x", ItemKind::Action, None), "billing");
        assert_eq!(
            domain_of("app::elsewhere::x", ItemKind::Action, Some("cerebra")),
            "",
            "outside the layout"
        );
    }

    /// Every layout the generators write (ADR 0013 D3): the root unset, plain, renamed, nested and
    /// named like a kind directory, with and without domains, for each kind; and a subdirectory
    /// group in each.
    #[test]
    fn domains_and_groups_in_every_layout() {
        let kinds = [
            (ItemKind::Procedure, "procedures"),
            (ItemKind::Action, "actions"),
            (ItemKind::Query, "queries"),
        ];
        // (CEREBRA_ROOT, the modules the root becomes)
        let roots: [(Option<&str>, &str); 6] = [
            (None, ""),
            (Some("logic"), "logic::"),
            (Some("cerebra"), "cerebra_app::"),
            (Some("app/logic"), "app::logic::"),
            (Some("serde/logic"), "serde_app::logic::"),
            (Some("actions"), "actions::"),
        ];
        for (root, prefix) in roots {
            for (kind, directory) in kinds {
                for domain in ["", "billing", "billing_app", "logic_ops"] {
                    let domain_path = if domain.is_empty() {
                        String::new()
                    } else {
                        format!("{domain}::")
                    };
                    let module = format!("shop::{prefix}{domain_path}{directory}::item");
                    assert_eq!(domain_of(&module, kind, root), domain, "{module} under {root:?}");
                    let grouped = format!("shop::{prefix}{domain_path}{directory}::refunds::item");
                    assert_eq!(domain_of(&grouped, kind, root), domain, "{grouped} under {root:?}");
                    assert_eq!(
                        group_of(&grouped, kind, "item").as_deref(),
                        Some("refunds"),
                        "{grouped}"
                    );
                    assert_eq!(group_of(&module, kind, "item"), None, "{module}");
                }
            }
        }
        // The renamed form counts as the root only for a root that is renamed: under the root
        // `billing`, `billing_app` is a domain.
        assert_eq!(
            domain_of(
                "shop::billing::billing_app::actions::x",
                ItemKind::Action,
                Some("billing")
            ),
            "billing_app"
        );
        assert_eq!(
            domain_of("shop::billing_app::actions::x", ItemKind::Action, Some("billing")),
            "billing_app"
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
                model: None,
            }],
            group: None,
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
                        ItemKind::Procedure,
                        "Checkout",
                        vec!["durable"],
                        vec![
                            step("charge", StepKind::Action, vec![]),
                            step(
                                "Receipt",
                                StepKind::Procedure,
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
                "  ├── PROC  Checkout ····················· durable",
                "  │            → token: SensitiveString [sensitive]",
                "  │          ├── 1. A charge ·············· run_if",
                "  │          └── 2. P Receipt ····················",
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
                "PROC  Checkout ······· durable",
                "QERY  totals ·················",
                "",
            ]
        );
        assert_eq!(super::lines(&[], &options), None, "Brain's \"The brain map is empty\"");
    }

    #[test]
    fn the_group_is_the_subdirectory_below_the_kind() {
        assert_eq!(
            group_of("app::billing::actions::charge", ItemKind::Action, "charge"),
            None,
            "its own file"
        );
        assert_eq!(
            group_of("app::billing::actions", ItemKind::Action, "charge"),
            None,
            "declared in the kind"
        );
        assert_eq!(
            group_of(
                "app::billing::actions::refunds::partial_refund",
                ItemKind::Action,
                "partial_refund"
            ),
            Some("refunds".to_owned())
        );
        assert_eq!(
            group_of("app::actions::refunds", ItemKind::Action, "partial_refund"),
            Some("refunds".to_owned()),
            "a file that holds several items"
        );
        assert_eq!(
            group_of(
                "app::procedures::admin::users::register_user",
                ItemKind::Procedure,
                "RegisterUser"
            ),
            Some("admin/users".to_owned())
        );
        assert_eq!(
            group_of("app::elsewhere::x", ItemKind::Action, "x"),
            None,
            "outside the layout"
        );
        assert_eq!(
            group_of("app::actions::charge", ItemKind::Action, "charge<Checkout>"),
            None,
            "one entry per payload, in the action's own file"
        );
        // Review minor: `CEREBRA_ROOT=actions` above a query's `queries` directory.
        assert_eq!(
            group_of("app::actions::queries::open_orders", ItemKind::Query, "open_orders"),
            None
        );
        assert_eq!(
            domain_of("app::actions::queries::open_orders", ItemKind::Query, Some("actions")),
            ""
        );
        assert_eq!(
            domain_of(
                "app::actions::billing::queries::totals",
                ItemKind::Query,
                Some("actions")
            ),
            "billing"
        );
        assert_eq!(
            group_of("app::actions::billing::queries::totals", ItemKind::Query, "totals"),
            None
        );
    }

    fn grouped(kind: ItemKind, name: &str, group: Option<&str>) -> Item {
        Item {
            kind,
            name: name.to_owned(),
            markers: vec![],
            steps: vec![],
            fields: vec![],
            group: group.map(ToOwned::to_owned),
        }
    }

    fn brain_width(domains: bool) -> Options {
        Options {
            use_domains: domains,
            width: 71,
            ..Options::default()
        }
    }

    /// `PrinterTest` "should group items by subdirectory with domain headers".
    #[test]
    fn brain_s_groups_without_domains() {
        let map = vec![Domain {
            name: String::new(),
            items: vec![
                grouped(ItemKind::Procedure, "RootProcedure", None),
                grouped(ItemKind::Action, "AuthAction", Some("auth")),
                grouped(ItemKind::Action, "AuthAction2", Some("auth")),
                grouped(ItemKind::Query, "AuthQuery", Some("auth")),
            ],
        }];
        let lines = lines(&map, &brain_width(false)).unwrap();
        assert_eq!(
            lines,
            [
                format!(
                    "<fg=blue;options=bold>PROC</>  <fg=white>RootProcedure</><fg=#6C7280> {}</>",
                    "·".repeat(51)
                ),
                String::new(),
                "<fg=#6C7280;options=bold>AUTH</>".to_owned(),
                format!(
                    "  <fg=#6C7280>├── </><fg=yellow;options=bold>ACTN</>  <fg=white>AuthAction</><fg=#6C7280> {}</>",
                    "·".repeat(48)
                ),
                format!(
                    "  <fg=#6C7280>├── </><fg=yellow;options=bold>ACTN</>  <fg=white>AuthAction2</><fg=#6C7280> {}</>",
                    "·".repeat(47)
                ),
                format!(
                    "  <fg=#6C7280>└── </><fg=green;options=bold>QERY</>  <fg=white>AuthQuery</><fg=#6C7280> {}</>",
                    "·".repeat(49)
                ),
                String::new(),
            ]
        );
    }

    /// `PrinterTest` "should render multiple groups with separator between them".
    #[test]
    fn brain_s_groups_are_separated() {
        let map = vec![Domain {
            name: String::new(),
            items: vec![
                grouped(ItemKind::Action, "PayAction", Some("payment")),
                grouped(ItemKind::Action, "AuthAction", Some("auth")),
            ],
        }];
        let lines = plain(&lines(&map, &brain_width(false)).unwrap());
        assert_eq!(
            lines,
            [
                "AUTH".to_owned(),
                format!("  └── ACTN  AuthAction {}", "·".repeat(48)),
                String::new(),
                "PAYMENT".to_owned(),
                format!("  └── ACTN  PayAction {}", "·".repeat(49)),
                String::new(),
            ]
        );
    }

    /// `PrinterTest` "should group items by subdirectory with domains enabled", and ungrouped
    /// items before the groups keep the tree open.
    #[test]
    fn brain_s_groups_with_domains() {
        let map = vec![Domain {
            name: "my_domain".to_owned(),
            items: vec![
                grouped(ItemKind::Action, "Audit", None),
                grouped(ItemKind::Action, "PayAction", Some("payment")),
            ],
        }];
        let lines = plain(&lines(&map, &brain_width(true)).unwrap());
        assert_eq!(
            lines,
            [
                "  MY DOMAIN".to_owned(),
                format!("  ├── ACTN  Audit {}", "·".repeat(53)),
                String::new(),
                "  PAYMENT".to_owned(),
                format!("  └── ACTN  PayAction {}", "·".repeat(49)),
                String::new(),
            ]
        );
    }
}
