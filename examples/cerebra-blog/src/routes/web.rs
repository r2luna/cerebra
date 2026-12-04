use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::{PreventRequestForgery, ValidateSignature};
use laravel::prelude::*;
use laravel::session::StartSession;

use crate::http::handlers::{
    admin_posts, admin_subscribers, announcements, architecture, blog, confirmations, outbox, publications, sessions,
    subscriptions, unsubscriptions,
};
use crate::http::middleware::require_admin;

pub fn routes(route: &mut Router) {
    // Public: the `blog` domain.
    route.get("/", blog::index);
    route.get("/posts/{slug}", blog::show);

    // Subscribers: the `audience` domain. The emailed links are signed with `APP_KEY`, and
    // run without a session: it would keep each GET's full URL, token included, as the
    // `_previous.url` to go back to. (Forgery protection reads the session; these are GETs.)
    route.post("/subscriptions", subscriptions::store);
    route
        .middleware(ValidateSignature)
        .without_middleware::<StartSession>()
        .without_middleware::<PreventRequestForgery>()
        .group(|route| {
            route.get("/subscriptions/{subscriber}/confirm", confirmations::show);
            route.get("/unsubscribe/{delivery}", unsubscriptions::show);
        });

    // The admin's login: the `identity` domain.
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/admin/login", sessions::create);
        route.post("/admin/login", sessions::store);
    });

    // The admin: logged-in admins only. Every change is a `publishing` procedure; the
    // subscribers, the Outbox and the announcements are `audience`'s.
    route.middleware(Authenticate).middleware(require_admin).group(|route| {
        route.get("/admin", async || Redirect::to("/admin/posts"));
        route.post("/admin/logout", sessions::destroy);
        route.get("/admin/posts", admin_posts::index);
        route.get("/admin/posts/create", admin_posts::create);
        route.post("/admin/posts", admin_posts::store);
        route.get("/admin/posts/{id}/edit", admin_posts::edit);
        route.put("/admin/posts/{id}", admin_posts::update);
        route.delete("/admin/posts/{id}", admin_posts::destroy);
        route.post("/admin/posts/{id}/publication", publications::store);
        route.delete("/admin/posts/{id}/publication", publications::destroy);
        route.get("/admin/subscribers", admin_subscribers::index);
        route.get("/admin/outbox", outbox::index);
        route.get("/admin/outbox/{id}/delivered", outbox::delivered);
        route.put("/admin/chaos", outbox::update_chaos);
        route.get("/admin/announcements", announcements::index);
        route.post("/admin/announcements/{id}/retry", announcements::retry);
        route.get("/admin/architecture", architecture::show);
    });

    route
        .fallback(async || laravel::abort(404))
        .without_middleware::<PreventRequestForgery>();
}
