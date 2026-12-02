//! The provider boots in a package test application.

mod common;

#[laravel::test]
async fn the_application_boots_with_the_provider() {
    common::create().boot().await.expect("the application boots");
}
