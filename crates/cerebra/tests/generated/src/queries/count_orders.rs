//! The `count_orders` query.

/// Reads data and returns it, without changing anything.
///
/// # Errors
///
/// The error of a read that failed.
#[cerebra::query]
pub async fn count_orders() -> laravel::Result<()> {
    Ok(())
}
