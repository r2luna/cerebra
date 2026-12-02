//! `#[cerebra::procedure]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Item, ItemStruct};

use crate::options;

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let options = options::parse(attribute, &["name", "queue", "queued!", "durable!"], "procedure")?;
    let structure = match syn::parse2::<Item>(item)? {
        Item::Struct(structure) => structure,
        other => {
            return Err(syn::Error::new_spanned(
                other,
                "`#[cerebra::procedure]` goes on a struct, such as `pub struct RegisterUserProcedure;`",
            ));
        }
    };
    let ItemStruct { ident, generics, .. } = &structure;
    if !generics.params.is_empty() || generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            generics,
            "a procedure can't be generic: it has one concrete payload type (ADR 0001)",
        ));
    }
    let explicit_name = options.value("name").map(options::string).transpose()?;
    let queue = options.value("queue").map(options::string).transpose()?;
    let name = if let Some(name) = &explicit_name {
        quote!(#name)
    } else {
        quote!(::core::concat!(
            ::core::module_path!(),
            "::",
            ::core::stringify!(#ident)
        ))
    };
    let payload = quote!(<#ident as ::cerebra::Procedure>::Payload);
    let queue_const = options::option_tokens(queue.as_ref());
    let (job_items, job_name) = if options.flag("queued").is_some() {
        dispatchable(ident, &payload, explicit_name.as_ref(), queue.as_ref())
    } else {
        (quote!(), quote!(::core::option::Option::None))
    };
    let durable_items = match options.flag("durable") {
        Some(flag) => durable(ident, &payload, flag, &options, explicit_name.as_ref(), queue.as_ref())?,
        None => quote!(),
    };
    let is_durable = options.flag("durable").is_some();
    let runner = runner(ident, &payload, options.flag("queued").is_some(), is_durable);
    let runner_fn = format_ident!("__cerebra_runner_{ident}");

    Ok(quote! {
        #structure

        impl ::cerebra::__private::Named for #ident {
            const NAME: &'static str = #name;
            const QUEUE: ::core::option::Option<&'static str> = #queue_const;
        }

        #job_items

        #durable_items

        #runner

        impl #ident {
            /// The procedure's stable name, used in events, logs and `cerebra:show`.
            pub const NAME: &'static str = <Self as ::cerebra::__private::Named>::NAME;

            /// Run every step now, in order, inside one database transaction.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the first error a step returns, after rolling the transaction back.
            pub async fn run(payload: #payload) -> ::laravel::Result<#payload> {
                ::cerebra::__private::run_procedure::<Self>(payload).await
            }

            /// This procedure as a step of another procedure with the same payload.
            #[must_use]
            pub fn step() -> ::cerebra::Step<#payload> {
                ::cerebra::Step::__new(
                    <Self as ::cerebra::__private::Named>::NAME,
                    ::cerebra::StepKind::Procedure,
                    ::cerebra::__private::nested::<Self>,
                )
                .__flatten(
                    <Self as ::cerebra::Procedure>::steps,
                    <Self as ::cerebra::__private::Named>::QUEUE,
                )
            }
        }

        ::cerebra::__private::inventory::submit! {
            ::cerebra::registry::ProcedureInfo {
                name: ::core::stringify!(#ident),
                path: <#ident as ::cerebra::__private::Named>::NAME,
                module: ::core::module_path!(),
                payload: ::core::any::type_name::<#payload>,
                sensitive: <#payload as ::cerebra::Payload>::sensitive_keys,
                steps: ::cerebra::__private::steps::<#ident>,
                queue: #queue_const,
                job: #job_name,
                durable: #is_durable,
                fields: <#payload as ::cerebra::Payload>::__fields,
                runner: #runner_fn,
            }
        }
    })
}

/// The function `cerebra:run` gets the procedure's runner from: `None` when the payload doesn't
/// deserialize, which autoref specialization decides here, where the payload type is known
/// (ADR 0007). A queued procedure can also be dispatched, and a durable one started.
fn runner(ident: &syn::Ident, payload: &TokenStream, queued: bool, durable: bool) -> TokenStream {
    let name = format_ident!("__cerebra_runner_{ident}");
    let send = if durable {
        Some((quote!(Durable), quote!(start)))
    } else if queued {
        Some((quote!(Queued), quote!(dispatch)))
    } else {
        None
    };
    let dispatch = send.map_or_else(
        || quote!(::core::option::Option::None),
        |(kind, method)| {
            quote! {
                ::core::option::Option::Some((
                    ::cerebra::registry::Dispatch::#kind,
                    (|payload: #payload| -> ::cerebra::BoxFuture<'static, ::laravel::Result<::std::string::String>> {
                        ::std::boxed::Box::pin(async move {
                            #ident::#method(payload).await.map(|id| ::std::string::ToString::to_string(&id))
                        })
                    }) as ::cerebra::__private::Sender<#payload>,
                ))
            }
        },
    );
    quote! {
        #[doc(hidden)]
        #[allow(non_snake_case)]
        fn #name() -> ::core::option::Option<::cerebra::registry::Runner> {
            #[allow(unused_imports)]
            use ::cerebra::__private::{Decodable as _, NotDecodable as _};
            let decode = (&::cerebra::__private::Probe::<#payload>::new()).decoder()?;
            ::core::option::Option::Some(::cerebra::__private::procedure_runner::<#ident>(decode, #dispatch))
        }
    }
}

/// `#[cerebra::procedure(queued)]`: the whole procedure as one job (ADR 0004). Opt-in, since
/// the payload must then serialize, which many payloads don't. Returns the items and the
/// registry's job name.
fn dispatchable(
    ident: &syn::Ident,
    payload: &TokenStream,
    name: Option<&syn::LitStr>,
    queue: Option<&syn::LitStr>,
) -> (TokenStream, TokenStream) {
    let job = format_ident!("{ident}Job");
    let mut job_options = Vec::new();
    if let Some(name) = name {
        job_options.push(quote!(name = #name));
    }
    if let Some(queue) = queue {
        job_options.push(quote!(queue = #queue));
    }
    let job_doc = format!("The job that runs the [`{ident}`] procedure in a worker.");
    let items = quote! {
        #[doc = #job_doc]
        #[derive(::laravel::queue::Queueable)]
        pub struct #job {
            /// The payload, its sensitive values encrypted (ADR 0002 D5).
            pub payload: ::cerebra::Stored<#payload>,
        }

        #[::laravel::queue::job(#(#job_options),*)]
        impl #job {
            async fn handle(self, attempt: &::laravel::queue::Attempt) -> ::laravel::Result<()> {
                ::cerebra::__private::run_dispatched::<#ident>(self.payload.0, attempt).await
            }
        }

        impl #ident {
            /// Validate the payload and queue the whole procedure as one job, on the procedure's
            /// queue; a worker runs it like `run`.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the queue's error.
            pub async fn dispatch(payload: #payload) -> ::laravel::Result<::cerebra::JobId> {
                ::cerebra::__private::dispatch_procedure::<Self, _, _>(payload, |payload| {
                    ::core::future::IntoFuture::into_future(#job { payload: ::cerebra::Stored(payload) }.dispatch())
                })
                .await
            }
        }
    };
    (
        items,
        quote!(::core::option::Option::Some(<#job as ::laravel::queue::Job>::NAME)),
    )
}

/// `#[cerebra::procedure(durable)]`, Brain's `$chain = true`: a concrete Laravel workflow, the
/// adapter, whose `handle` runs every step as a recorded step of a Laravel run (ADR 0005 D1).
/// Laravel finds a run's workflow by name, so the name must be explicit and stable.
fn durable(
    ident: &syn::Ident,
    payload: &TokenStream,
    flag: &syn::Path,
    options: &options::Options,
    name: Option<&syn::LitStr>,
    queue: Option<&syn::LitStr>,
) -> syn::Result<TokenStream> {
    if let Some(queued) = options.flag("queued") {
        return Err(syn::Error::new_spanned(
            queued,
            "a procedure is `durable` or `queued`, not both: a durable run already advances in queue workers",
        ));
    }
    let Some(name) = name else {
        return Err(syn::Error::new_spanned(
            flag,
            "a durable procedure needs a stable name, such as `#[cerebra::procedure(durable, name = \"users.register\")]`: \
             Laravel finds a run's workflow by name, so a run in flight would be lost if the type moved",
        ));
    };
    let adapter = format_ident!("{ident}Workflow");
    let mut workflow_options = vec![quote!(name = #name)];
    if let Some(queue) = queue {
        workflow_options.push(quote!(queue = #queue));
    }
    let doc = format!("The Laravel workflow that runs the [`{ident}`] procedure durably, step by step.");
    Ok(quote! {
        #[doc = #doc]
        #[derive(::laravel::queue::Queueable)]
        pub struct #adapter {
            /// The payload, its sensitive values encrypted (ADR 0002 D5).
            pub payload: ::cerebra::Stored<#payload>,
        }

        #[::laravel::workflow::workflow(#(#workflow_options),*)]
        impl #adapter {
            async fn handle(
                self,
                run: &::laravel::workflow::Run,
            ) -> ::laravel::Result<::cerebra::Stored<#payload>> {
                ::cerebra::__private::drive_durable::<#ident>(run, self.payload.0).await
            }
        }

        impl #ident {
            /// Validate the payload and start a durable run: each step runs once in a queue
            /// worker, recorded with the payload it leaves, and a resumed run replays the
            /// recorded steps instead of running them again.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the workflow store's error.
            pub async fn start(payload: #payload) -> ::laravel::Result<::cerebra::__private::RunId> {
                Self::start_with(payload, |start| start).await
            }

            /// Like `start`, with Laravel's start options: `options` receives the
            /// `PendingStart` to configure, as in
            /// `start_with(payload, |start| start.unique("orders.42").purge_when_finished())`.
            /// The payload is validated first, with its rule messages redacted, as `start` does.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the workflow store's error.
            pub async fn start_with<Pending, Output>(
                payload: #payload,
                options: impl ::core::ops::FnOnce(::laravel::workflow::PendingStart<#adapter>) -> Pending,
            ) -> ::laravel::Result<Output>
            where
                Pending: ::core::future::IntoFuture<Output = ::laravel::Result<Output>>,
            {
                ::cerebra::__private::start_durable::<Self, _, _, _>(payload, |payload| {
                    options(#adapter { payload }.start())
                })
                .await
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn a_procedure_gets_a_name_run_and_step() {
        let output = expand(
            quote!(),
            quote!(
                pub struct RegisterUser;
            ),
        )
        .unwrap()
        .to_string();
        assert!(output.contains(":: core :: module_path ! ()"), "{output}");
        assert!(output.contains("pub async fn run"), "{output}");
        assert!(output.contains("StepKind :: Procedure"), "{output}");

        let named = expand(
            quote!(name = "users.register"),
            quote!(
                struct RegisterUser;
            ),
        )
        .unwrap()
        .to_string();
        assert!(
            named.contains("const NAME : & 'static str = \"users.register\""),
            "{named}"
        );
    }

    #[test]
    fn a_queued_procedure_gets_a_job_and_dispatch() {
        let output = expand(
            quote!(queued, queue = "procedures", name = "orders.place"),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(output.contains("pub struct PlaceJob"), "{output}");
        assert!(
            output.contains("job (name = \"orders.place\" , queue = \"procedures\")"),
            "{output}"
        );
        assert!(output.contains("pub async fn dispatch"), "{output}");
        assert!(output.contains("const QUEUE : :: core :: option :: Option < & 'static str > = :: core :: option :: Option :: Some (\"procedures\")"), "{output}");
        let plain = expand(
            quote!(queued),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(plain.contains("job ()"), "{plain}");
    }

    #[test]
    fn a_durable_procedure_gets_an_adapter_and_start() {
        let output = expand(
            quote!(durable, name = "orders.place", queue = "procedures"),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(output.contains("pub struct PlaceWorkflow"), "{output}");
        assert!(
            output.contains("workflow :: workflow (name = \"orders.place\" , queue = \"procedures\")"),
            "{output}"
        );
        assert!(output.contains("drive_durable :: < Place >"), "{output}");
        assert!(output.contains("pub async fn start"), "{output}");
        assert!(output.contains("pub async fn start_with"), "{output}");
        assert!(output.contains("durable : true"), "{output}");
        assert!(!output.contains("PlaceJob"), "{output}");

        let plain = expand(
            quote!(durable, name = "orders.place"),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(
            plain.contains("workflow :: workflow (name = \"orders.place\")"),
            "{plain}"
        );
        let not_durable = expand(
            quote!(),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(not_durable.contains("durable : false"), "{not_durable}");
    }

    #[test]
    fn invalid_procedures_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(retries = 3),
                quote!(
                    struct W;
                ),
                "expected `name` or `queue` or `queued` or `durable`",
            ),
            (
                quote!(durable),
                quote!(
                    struct W;
                ),
                "needs a stable name",
            ),
            (
                quote!(durable, queued, name = "w"),
                quote!(
                    struct W;
                ),
                "`durable` or `queued`, not both",
            ),
            (
                quote!(queue = 1),
                quote!(
                    struct W;
                ),
                "non-empty string",
            ),
            (
                quote!(name = ""),
                quote!(
                    struct W;
                ),
                "non-empty string",
            ),
            (
                quote!(),
                quote!(
                    fn w() {}
                ),
                "goes on a struct",
            ),
            (
                quote!(),
                quote!(
                    struct W<P>(P);
                ),
                "can't be generic",
            ),
            (
                quote!(),
                quote!(
                    struct W
                    where
                        u8: Copy;
                ),
                "can't be generic",
            ),
            (quote!(), quote!(not an item), "expected"),
        ] {
            let error = expand(attribute, item).unwrap_err().to_string();
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }
}
