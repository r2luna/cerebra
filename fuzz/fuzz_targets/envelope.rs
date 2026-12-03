//! Stored payloads, tampered with: a real stored payload changed at the bytes the fuzzer picks,
//! and the fuzzer's bytes as they are. Restoring never panics, and its error never quotes a
//! secret.

#![no_main]

use std::sync::OnceLock;

use arbitrary::Arbitrary;
use cerebra::{Sensitive, SensitiveString, Stored};
use libfuzzer_sys::fuzz_target;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SECRET: &str = "fuzz-secret-value-0123456789";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Card {
    pub holder: String,
    pub number: SensitiveString,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cerebra::Payload)]
#[payload(no_validate)]
pub struct Checkout {
    pub email: String,
    pub password: SensitiveString,
    pub pin: Sensitive<u32>,
    pub codes: Vec<SensitiveString>,
    pub card: Option<Card>,
}

fn checkout() -> Checkout {
    Checkout {
        email: "john@example.com".into(),
        password: SECRET.into(),
        pin: Sensitive::new(4242),
        codes: vec![format!("{SECRET}-1").into()],
        card: Some(Card {
            holder: "John".into(),
            number: format!("{SECRET}-card").into(),
        }),
    }
}

struct Harness {
    runtime: tokio::runtime::Runtime,
    app: laravel::Application,
    stored: String,
}

fn harness() -> &'static Harness {
    static HARNESS: OnceLock<Harness> = OnceLock::new();
    HARNESS.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let app = laravel::Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([
                ("APP_KEY", "base64:DNDp36vIo+iFGzmbSEkMUgnrthgX3wMvwaSzIaFWUc8="),
                ("DB_CONNECTION", "sqlite"),
                ("DATABASE_URL", "sqlite::memory:"),
            ])
            .create();
        let stored = runtime
            .block_on(app.scope(async || serde_json::to_string(&Stored(checkout()))))
            .expect("a stored payload");
        Harness { runtime, app, stored }
    })
}

#[derive(Debug, Arbitrary)]
struct Input {
    /// Byte changes to the real stored payload: (position, XOR mask).
    changes: Vec<(u16, u8)>,
    /// Where to cut it, if anywhere.
    cut: Option<u16>,
    /// Bytes to restore as they are.
    raw: Vec<u8>,
}

fn restore(text: &str) {
    let checks = |message: String| {
        assert!(!message.contains(SECRET), "an error quoted a secret: {message}");
    };
    if let Err(error) = serde_json::from_str::<Stored<Checkout>>(text) {
        checks(error.to_string());
    }
    if let Err(error) = serde_json::from_str::<SensitiveString>(text) {
        checks(error.to_string());
    }
    if let Err(error) = serde_json::from_str::<Stored<Sensitive<Value>>>(text) {
        checks(error.to_string());
    }
}

fuzz_target!(|input: Input| {
    let harness = harness();
    let mut bytes = harness.stored.clone().into_bytes();
    for (position, mask) in &input.changes {
        let index = usize::from(*position) % bytes.len();
        bytes[index] ^= mask;
    }
    if let Some(cut) = input.cut {
        bytes.truncate(usize::from(cut) % (bytes.len() + 1));
    }
    let tampered = String::from_utf8_lossy(&bytes).into_owned();
    let raw = String::from_utf8_lossy(&input.raw).into_owned();
    harness.runtime.block_on(harness.app.scope(async || {
        restore(&tampered);
        restore(&raw);
    }));
});
