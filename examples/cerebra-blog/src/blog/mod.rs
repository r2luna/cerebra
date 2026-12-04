//! The `blog` domain: what the public reads. Only queries: nothing here changes data, and only
//! published posts (a `published_at` that has passed) are ever returned.

pub mod queries;
