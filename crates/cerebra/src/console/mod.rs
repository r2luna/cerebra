//! Cerebra's console commands (ADR 0007, ADR 0012): `make:procedure`, `make:action`, `make:query`,
//! `cerebra:show`, `cerebra:run` and `cerebra:install`. The provider discovers them with `app.discover`.

pub(crate) mod install;
pub(crate) mod json;
pub(crate) mod make;
pub(crate) mod modules;
pub(crate) mod run;
pub(crate) mod show;

use laravel::config::Section;
use laravel::console::{Console, command};

use self::make::{Kind, Request};
use crate::CerebraConfig;

/// Create a procedure: its payload struct and its step list.
#[command("make:procedure")]
pub async fn make_procedure(
    /// The procedure's name, such as `RegisterUser`.
    name: Option<String>,
    /// Its domain, with `CEREBRA_USE_DOMAINS=true`.
    domain: Option<String>,
    /// Also create a test in `tests/`.
    #[arg(long)]
    test: bool,
    config: Section<CerebraConfig>,
    console: &mut Console,
) -> laravel::Result<u8> {
    make(Kind::Procedure, name, domain, None, test, &config, console).await
}

/// Create an action: an `async fn` over a payload.
#[command("make:action")]
pub async fn make_action(
    /// The action's name, such as `create_user`.
    name: Option<String>,
    /// Its domain, with `CEREBRA_USE_DOMAINS=true`.
    domain: Option<String>,
    /// Also create a test in `tests/`.
    #[arg(long)]
    test: bool,
    config: Section<CerebraConfig>,
    console: &mut Console,
) -> laravel::Result<u8> {
    make(Kind::Action, name, domain, None, test, &config, console).await
}

/// Create a query: a function that reads data.
#[command("make:query")]
pub async fn make_query(
    /// The query's name, such as `active_users`.
    name: Option<String>,
    /// Its domain, with `CEREBRA_USE_DOMAINS=true`.
    domain: Option<String>,
    /// The model it reads, in `crate::models`, such as `User`.
    #[arg(long)]
    model: Option<String>,
    /// Also create a test in `tests/`.
    #[arg(long)]
    test: bool,
    config: Section<CerebraConfig>,
    console: &mut Console,
) -> laravel::Result<u8> {
    make(Kind::Query, name, domain, model, test, &config, console).await
}

/// Ask for what's missing, Brain's `afterPromptingForMissingArguments`, then generate.
async fn make(
    kind: Kind,
    name: Option<String>,
    domain: Option<String>,
    model: Option<String>,
    test: bool,
    config: &CerebraConfig,
    console: &mut Console,
) -> laravel::Result<u8> {
    let base = laravel::config().app.base_path.clone();
    let prompted = name.is_none();
    let name = match name {
        Some(name) => name,
        None => {
            console
                .ask(format!("What should the {} be named?", kind.label()))
                .required(true)
                .await?
        }
    };
    let domain = match domain {
        None if config.use_domains => Some(
            console
                .ask("What domain does it belong to?")
                .autocomplete(make::domains(&base, config))
                .required(true)
                .await?,
        ),
        domain => domain,
    };
    let test = test || (prompted && console.confirm("Create a test too?").default(false).await?);
    let request = Request {
        name: &name,
        domain: domain.as_deref(),
        model: model.as_deref(),
        test,
    };
    match make::generate(&base, config, kind, &request) {
        Ok(generated) => {
            if let Some(warning) = &generated.warning {
                console.warn(warning);
            }
            for path in &generated.declared {
                console.info(format!("Declared the module in {}", path.display()));
            }
            for path in &generated.created {
                console.success(format!("Created {}", path.display()));
            }
            Ok(0)
        }
        Err(error) => {
            console.error(format!("The {} wasn't created: {error}.", kind.label()));
            Ok(1)
        }
    }
}

/// Show every procedure, action and query, by domain (Brain's `brain:show`). `-v` lists each
/// procedure's steps, `-vv` the payloads' fields.
#[command("cerebra:show")]
#[allow(clippy::fn_params_excessive_bools, reason = "the command's flags")]
pub async fn cerebra_show(
    /// Show only procedures, with their steps.
    #[arg(short, long)]
    procedures: bool,
    /// Show only actions.
    #[arg(short, long)]
    actions: bool,
    /// Show only queries.
    #[arg(short = 'Q', long)]
    queries: bool,
    /// Show only the items whose name contains this text.
    #[arg(long)]
    filter: Option<String>,
    /// Show only the domains whose name contains this text.
    #[arg(long)]
    domain: Option<String>,
    /// Print the whole registry as JSON (`"schema": "cerebra.registry/1"`), for tools and
    /// coding agents; the other options don't apply.
    #[arg(long)]
    json: bool,
    config: Section<CerebraConfig>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if json {
        console.line(format!("{:#}", json::registry(config.root_dir())));
        return Ok(0);
    }
    let verbosity = if console.is_very_verbose() {
        2
    } else {
        u8::from(console.is_verbose())
    };
    let options = show::Options {
        only: show::Only {
            procedures,
            actions,
            queries,
        },
        filter,
        domain,
        verbosity,
        use_domains: config.use_domains,
        width: width(std::env::var("COLUMNS").ok().as_deref()),
    };
    let Some(lines) = show::lines(&show::map(config.root_dir()), &options) else {
        console.error("Cerebra found no procedures, actions or queries.");
        return Ok(1);
    };
    for line in lines {
        console.markup(line);
    }
    Ok(0)
}

/// The terminal's width from `COLUMNS`, or 80.
pub(crate) fn width(columns: Option<&str>) -> usize {
    columns
        .and_then(|columns| columns.trim().parse().ok())
        .filter(|width| *width >= 40)
        .unwrap_or(80)
}

/// Install Cerebra's skill for the application's coding agents: `.agents/skills/cerebra/`, and a
/// Cerebra section in `AGENTS.md`. Running it again refreshes both.
#[command("cerebra:install")]
pub async fn cerebra_install(console: &mut Console) -> laravel::Result<u8> {
    let base = laravel::config().app.base_path.clone();
    match install::install(&base) {
        Ok(changes) => {
            for (path, change) in changes {
                let path = path.display();
                match change {
                    install::Change::Created => console.success(format!("Created {path}")),
                    install::Change::Updated => console.success(format!("Updated {path}")),
                    install::Change::Unchanged => console.info(format!("{path} is up to date")),
                }
            }
            Ok(0)
        }
        Err(error) => {
            console.error(format!("Cerebra's skill wasn't installed: {error}."));
            Ok(1)
        }
    }
}

/// Run a procedure or an action now, or send it, after asking for its payload (Brain's
/// `brain:run`). Sensitive fields are asked for without echo, masked in the preview, and never
/// written to `storage/cerebra/history.json`.
#[command("cerebra:run")]
pub async fn cerebra_run(
    /// Run a previous run again, from the history; its sensitive fields are asked for again.
    #[arg(long)]
    rerun: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    run::run(console, rerun).await
}
