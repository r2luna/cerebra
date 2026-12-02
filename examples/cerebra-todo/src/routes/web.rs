use laravel::prelude::*;

use crate::http::handlers::{chaos, completions, protections, todos};

pub fn routes(route: &mut Router) {
    route.get("/", todos::index);
    route.post("/todos", todos::store);
    route.delete("/todos/{id}", todos::destroy);
    route.post("/todos/{id}/completion", completions::store);
    route.put("/todos/{id}/protection", protections::update);
    route.put("/chaos", chaos::update);
    route.post("/runs/{id}/retry", completions::retry);

    route.fallback(async || laravel::abort(404));
}
