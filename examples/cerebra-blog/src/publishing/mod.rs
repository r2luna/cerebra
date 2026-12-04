//! The `publishing` domain: the admin's post CRUD. Its procedures share two actions,
//! `slugify_title` and `find_post`, written against the traits below (Cerebra's
//! `payloads = [..]`): each payload implements them from its fields with `#[payload(get = ..)]`.

pub mod actions;
pub mod procedures;

/// What `slugify_title` needs of a payload: the title, the post being edited (none when
/// creating), and where the slug goes.
pub trait Sluggable {
    fn title(&self) -> &String;
    fn post_id(&self) -> &Option<i64>;
    fn slug_mut(&mut self) -> &mut Option<String>;
}

/// What `find_post` needs of a payload: the post, and where its slug goes.
pub trait Targeted {
    fn post_id(&self) -> &Option<i64>;
    fn slug_mut(&mut self) -> &mut Option<String>;
}
