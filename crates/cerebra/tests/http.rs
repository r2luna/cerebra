//! `cerebra::Error::InvalidPayload` over HTTP (ADR 0006 D4): a `422` in the shapes Laravel uses
//! for its own invalid input, with every message redacted, and old input that never holds a
//! raw request value. Includes the Phase 5 review's reproductions.

#![allow(clippy::unused_async, reason = "fixtures stand in for user code")]

mod common;

use cerebra::SensitiveString;
use cerebra::prelude::*;
use laravel::hash::Password;
use laravel::http::Request;
use laravel::inertia;
use laravel::testing::prelude::*;
use serde::Serialize;

const SECRET: &str = "synthetic-http-token";

struct RejectToken;

impl laravel::validation::ValidationRule for RejectToken {
    async fn validate(&self, field: &laravel::validation::Field<'_>) -> Result<(), laravel::validation::RuleError> {
        std::future::ready(()).await;
        let text = field.value.and_then(|value| value.as_str()).unwrap_or_default();
        Err(laravel::validation::RuleError::invalid(format!(
            "invalid token: {text}"
        )))
    }
}

/// The form's payload: a renamed sensitive field, as a client submits it (`apiToken`).
#[laravel::input]
#[derive(Serialize, cerebra::Payload)]
pub struct SignUp {
    #[validate(email)]
    pub email: String,
    #[serde(rename = "apiToken")]
    #[sensitive]
    #[validate(RejectToken)]
    pub api_token: SensitiveString,
}

#[cerebra::action]
pub async fn create_account(_payload: &mut SignUp) {}

#[cerebra::procedure]
pub struct Register;

impl Procedure for Register {
    type Payload = SignUp;

    fn steps() -> Steps<SignUp> {
        steps![create_account]
    }
}

/// Parses the payload from the request and runs the procedure: the custom rule rejects the
/// token, quoting it, and the email rule rejects an invalid email.
async fn store(request: Request) -> laravel::Result<&'static str> {
    Register::run(request.parse::<SignUp>()?).await?;
    Ok("registered")
}

#[laravel::input]
struct PinForm {
    email: String,
    pin: Password,
}

/// The review's typed-password case: a `Password` parsed by the handler, then a payload of
/// its own that fails.
async fn with_a_pin(request: Request) -> laravel::Result<&'static str> {
    let form = request.parse::<PinForm>()?;
    assert_eq!(form.pin.as_str(), SECRET);
    Register::run(SignUp {
        email: form.email,
        api_token: "a separate value".into(),
    })
    .await?;
    Ok("registered")
}

/// The review's server-error case: a real `InvalidPayload` re-raised as a `500`.
async fn internal_failure() -> laravel::Result<&'static str> {
    let error = Register::run(SignUp {
        email: "reconciliation-backend".into(),
        api_token: SECRET.into(),
    })
    .await
    .err()
    .expect("invalid");
    let invalid = error.downcast_ref::<cerebra::Error>().expect("InvalidPayload").clone();
    Err(laravel::Error::new(500, invalid))
}

async fn sign_up_page() -> inertia::Page {
    inertia::render("SignUp", ())
}

struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {}

fn app() -> Application {
    common::configure()
        .with_env("APP_DEBUG", "false")
        .with_middleware(|middleware, _| {
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route.get("/sign-up", sign_up_page);
                    route.post("/sign-up", store);
                    route.post("/pin", with_a_pin);
                    route.post("/internal", internal_failure);
                })
                .api(|route| {
                    route.post("/sign-up", store);
                })
                .routes(|route| {
                    route.post("/hooks/sign-up", store);
                });
        })
        .create()
}

/// A request that expects JSON: `422` with Laravel's `{message, errors}` shape, redacted.
#[laravel::test(app = app)]
async fn a_json_request_gets_a_redacted_422(app: Application) {
    let response = app
        .post("/sign-up")
        .json(serde_json::json!({ "email": "not an email", "apiToken": SECRET }))
        .await;
    response
        .assert_unprocessable()
        .assert_invalid(&["email", "apiToken"])
        .assert_invalid_messages(&[("apiToken", "invalid token: [redacted]")]);
    let body = response.text();
    assert!(!body.contains(SECRET), "{body}");
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        json["message"].as_str().is_some_and(|message| !message.is_empty()),
        "{json}"
    );
    assert_eq!(json["errors"]["apiToken"][0], "invalid token: [redacted]");
}

/// Review blocker 1: a browser form is redirected back with the errors; its old input holds
/// the payload's unredacted fields, by their wire names, and never the renamed secret.
#[laravel::test(app = app)]
async fn a_renamed_secret_is_never_flashed(app: Application) {
    app.post("/sign-up")
        .from("/sign-up")
        .form([("email", "not an email"), ("apiToken", SECRET)])
        .await
        .assert_redirect_back_with_errors(&["email", "apiToken"])
        .assert_invalid_messages(&[("apiToken", "invalid token: [redacted]")])
        .assert_session_has_input("email", "not an email")
        .assert_session_missing_input("apiToken")
        .assert_session_missing_input("api_token");
}

/// Review blocker 2: a `Password` the handler parsed is never flashed.
#[laravel::test(app = app)]
async fn a_password_parsed_by_the_handler_is_never_flashed(app: Application) {
    app.post("/pin")
        .from("/pin")
        .form([("email", "not an email"), ("pin", SECRET)])
        .await
        .assert_redirect_back_with_errors(&["email"])
        .assert_session_has_input("email", "not an email")
        .assert_session_missing_input("pin");
}

/// Review major: a server error keeps Laravel's generic production response, without the
/// field errors, for JSON clients too.
#[laravel::test(app = app)]
async fn a_server_error_keeps_the_production_response(app: Application) {
    let response = app.post("/internal").json(serde_json::json!({})).await;
    response.assert_status(500);
    let body = response.text();
    assert!(body.contains("Server Error"), "{body}");
    assert!(!body.contains("reconciliation"), "{body}");
    assert!(!body.contains(SECRET), "{body}");
}

/// An Inertia visit takes the same redirect, and the page it lands on receives the errors in
/// its `errors` prop.
#[laravel::test(app = app)]
async fn an_inertia_page_receives_the_errors(app: Application) {
    let page = app
        .post("/sign-up")
        .from("/sign-up")
        .header("X-Inertia", "true")
        .form([("email", "not an email"), ("apiToken", SECRET)])
        .follow_redirects()
        .await
        .assert_inertia();
    page.component("SignUp")
        .equals("errors.email", "The email field must be a valid email address.")
        .equals("errors.apiToken", "invalid token: [redacted]");
}

/// The `api` group negotiates JSON by itself: a plain form without `Accept` gets JSON errors.
#[laravel::test(app = app)]
async fn an_api_route_answers_json_without_an_accept_header(app: Application) {
    let response = app
        .post("/api/sign-up")
        .form([("email", "not an email"), ("apiToken", SECRET)])
        .await;
    response.assert_unprocessable().assert_invalid(&["email", "apiToken"]);
    let json: serde_json::Value = serde_json::from_str(&response.text()).unwrap();
    assert_eq!(json["errors"]["apiToken"][0], "invalid token: [redacted]");
    assert!(!response.text().contains(SECRET));
}

/// Without a session or JSON, Laravel's own `422` page, which shows no field message.
#[laravel::test(app = app)]
async fn a_request_without_a_session_gets_the_error_page(app: Application) {
    let response = app
        .post("/hooks/sign-up")
        .form([("email", "x"), ("apiToken", SECRET)])
        .await;
    response.assert_unprocessable();
    assert!(!response.text().contains(SECRET));
}
