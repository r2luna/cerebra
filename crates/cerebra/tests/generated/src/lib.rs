// The application's library.

pub mod actions;
pub mod billing;
pub mod cerebra_app;
#[path = "custom/logic_root.rs"]
pub mod logic;
pub mod procedures;
pub mod queries;

pub mod inline_app {
    //! Declared inline.
    pub mod queries;
}

#[path = "elsewhere"]
pub mod moved {
    pub mod actions;
}
