use laravel::config::Section;

/// How the `audience` domain sends its emails.
#[derive(Clone, Debug, Section)]
pub struct Audience {
    /// How many subscribers one durable step of `AnnounceNewPost` emails. Small in development,
    /// so a handful of subscribers already makes several batches. With more subscribers than
    /// `batch_size` × the procedure's batch steps, the batches grow to fit.
    #[env("ANNOUNCE_BATCH_SIZE", default = 2)]
    pub batch_size: u64,

    /// How long a confirmation link works, in hours.
    #[env("SUBSCRIBE_CONFIRM_HOURS", default = 24)]
    pub confirm_hours: i64,
}
