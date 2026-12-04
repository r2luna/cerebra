use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::http::handlers::{admin_posts, architecture, blog, publications, sessions};
use crate::http::middleware::require_admin;

pub fn routes(route: &mut Router) {
    // Public: the `blog` domain.
    route.get("/", blog::index);
    route.get("/posts/{slug}", blog::show);

    // The admin's login: the `identity` domain.
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/admin/login", sessions::create);
        route.post("/admin/login", sessions::store);
    });

    // The admin: logged-in admins only. Every change is a `publishing` procedure.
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
        route.get("/admin/architecture", architecture::show);
    });

    route
        .fallback(async || laravel::abort(404))
        .without_middleware::<PreventRequestForgery>();
}
