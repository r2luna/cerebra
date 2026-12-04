use cerebra::CerebraServiceProvider;
use laravel::config::mail::MailerConfig;
use laravel::foundation::ApplicationBuilder;
use laravel::http::IntoResponse;
use laravel::inertia::props;
use laravel::url::InvalidSignature;
use laravel::{Application, inertia, model};

use crate::http::middleware::HandleInertiaRequests;
use crate::mail::mailbox::Mailbox;
use crate::models::User;
use crate::routes;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_schema(laravel::db::schema!("database/schema"))
        .with_config(|config, _| {
            config.mail.add_mailer("mailbox", MailerConfig::custom("mailbox"));
        })
        .with_services(|app| {
            app.mail().extend("mailbox", async |_, _| Ok(Mailbox));
        })
        .with_providers(|providers| {
            providers.add(CerebraServiceProvider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_errors(|errors, _| {
            // A changed or expired emailed link: a page that says so, not a bare 403.
            errors.render(|invalid: &InvalidSignature, request, status| {
                let outcome = if *invalid == InvalidSignature::Expired {
                    "link_expired"
                } else {
                    "link_invalid"
                };
                let page = request
                    .inertia()?
                    .render("subscriptions/Result", props! { outcome, email => None::<String> });
                Some((status, page).into_response())
            });
        })
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
