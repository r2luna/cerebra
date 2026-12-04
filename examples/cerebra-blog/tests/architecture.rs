//! The domains are visible: `cerebra:show --json` and the admin's Architecture page list
//! `audience`, `blog`, `publishing` and `identity`, and mark `AnnounceNewPost` durable.

mod support;

use std::collections::BTreeSet;

use laravel::testing::prelude::*;

/// The app's `.env` sets `CEREBRA_USE_DOMAINS=true`; `cerebra:show` reads the domain from each
/// item's module either way.
#[laravel::test]
async fn cerebra_show_json_lists_the_four_domains(app: Application) {
    let result = app.command("cerebra:show --json").await;
    result.assert_successful();
    let shown: serde_json::Value = serde_json::from_str(result.output()).expect("JSON");
    assert_eq!(shown["schema"], "cerebra.registry/1");
    let domains = |list: &str| -> BTreeSet<String> {
        shown[list]
            .as_array()
            .expect("a list")
            .iter()
            .filter_map(|item| item["domain"].as_str().map(ToOwned::to_owned))
            .collect()
    };
    let set = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<BTreeSet<_>>();
    assert_eq!(domains("queries"), set(&["audience", "blog"]));
    assert_eq!(domains("procedures"), set(&["audience", "identity", "publishing"]));
    assert_eq!(domains("actions"), set(&["audience", "identity", "publishing"]));
    let announce = shown["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|procedure| procedure["name"] == "AnnounceNewPost")
        .expect("AnnounceNewPost");
    assert_eq!(announce["durable"], true);
    assert_eq!(announce["domain"], "audience");
    let publish = shown["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|procedure| procedure["name"] == "PublishPost")
        .expect("PublishPost");
    let kinds: Vec<&str> = publish["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["action", "action", "action"]);
}

#[laravel::test]
async fn the_architecture_page_groups_by_domain(app: Application) -> laravel::Result<()> {
    let admin = support::admin().await?;
    let page = app
        .get("/admin/architecture")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia();
    page.component("admin/Architecture")
        .has_count("domains", 4)
        .equals("domains.0.name", "audience")
        .has_count("domains.0.procedures", 4)
        .equals("domains.0.procedures.0.name", "AnnounceNewPost")
        .equals("domains.0.procedures.0.durable", true)
        .has_count("domains.0.procedures.0.steps", 8)
        .equals("domains.0.procedures.0.steps.2.name", "send_batch")
        .equals("domains.0.procedures.0.steps.6.name", "send_batch#5")
        .equals("domains.0.procedures.0.steps.6.conditional", true)
        .equals("domains.0.procedures.1.durable", false)
        .has_count("domains.0.queries", 2)
        .equals("domains.1.name", "blog")
        .has_count("domains.1.queries", 3)
        .equals("domains.2.name", "identity")
        .equals("domains.2.procedures.0.name", "Authenticate")
        .has_count("domains.2.procedures.0.steps", 4)
        .equals("domains.3.name", "publishing")
        .has_count("domains.3.procedures", 5);
    Ok(())
}
