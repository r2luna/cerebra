//! The domains are visible: `cerebra:show --json` and the admin's Architecture page list
//! `blog`, `publishing` and `identity`.

mod support;

use std::collections::BTreeSet;

use laravel::testing::prelude::*;

/// The app's `.env` sets `CEREBRA_USE_DOMAINS=true`; `cerebra:show` reads the domain from each
/// item's module either way.
#[laravel::test]
async fn cerebra_show_json_lists_the_three_domains(app: Application) {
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
    assert_eq!(domains("queries"), BTreeSet::from(["blog".to_owned()]));
    assert_eq!(
        domains("procedures"),
        BTreeSet::from(["identity".to_owned(), "publishing".to_owned()])
    );
    assert_eq!(
        domains("actions"),
        BTreeSet::from(["identity".to_owned(), "publishing".to_owned()])
    );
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
    assert_eq!(kinds, ["action", "action", "queued"]);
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
        .has_count("domains", 3)
        .equals("domains.0.name", "blog")
        .has_count("domains.0.queries", 3)
        .equals("domains.1.name", "identity")
        .equals("domains.1.procedures.0.name", "Authenticate")
        .has_count("domains.1.procedures.0.steps", 4)
        .equals("domains.2.name", "publishing")
        .has_count("domains.2.procedures", 5);
    Ok(())
}
