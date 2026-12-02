//! `#[cerebra::workflow]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Item, ItemStruct};

use crate::options;

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let options = options::parse(attribute, &["name", "queue", "queued!"], "workflow")?;
    let structure = match syn::parse2::<Item>(item)? {
        Item::Struct(structure) => structure,
        other => {
            return Err(syn::Error::new_spanned(
                other,
                "`#[cerebra::workflow]` goes on a struct, such as `pub struct RegisterUserWorkflow;`",
            ));
        }
    };
    let ItemStruct { ident, generics, .. } = &structure;
    if !generics.params.is_empty() || generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            generics,
            "a workflow can't be generic: it has one concrete payload type (ADR 0001)",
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
    let payload = quote!(<#ident as ::cerebra::Workflow>::Payload);
    let queue_const = options::option_tokens(queue.as_ref());
    let (job_items, job_name) = if options.flag("queued").is_some() {
        dispatchable(ident, &payload, explicit_name.as_ref(), queue.as_ref())
    } else {
        (quote!(), quote!(::core::option::Option::None))
    };

    Ok(quote! {
        #structure

        impl ::cerebra::__private::Named for #ident {
            const NAME: &'static str = #name;
            const QUEUE: ::core::option::Option<&'static str> = #queue_const;
        }

        #job_items

        impl #ident {
            /// The workflow's stable name, used in events, logs and `cerebra:show`.
            pub const NAME: &'static str = <Self as ::cerebra::__private::Named>::NAME;

            /// Run every step now, in order, inside one database transaction.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the first error a step returns, after rolling the transaction back.
            pub async fn run(payload: #payload) -> ::laravel::Result<#payload> {
                ::cerebra::__private::run_workflow::<Self>(payload).await
            }

            /// This workflow as a step of another workflow with the same payload.
            #[must_use]
            pub fn step() -> ::cerebra::Step<#payload> {
                ::cerebra::Step::__new(
                    <Self as ::cerebra::__private::Named>::NAME,
                    ::cerebra::StepKind::Workflow,
                    ::cerebra::__private::nested::<Self>,
                )
            }
        }

        ::cerebra::__private::inventory::submit! {
            ::cerebra::registry::WorkflowInfo {
                name: ::core::stringify!(#ident),
                path: <#ident as ::cerebra::__private::Named>::NAME,
                payload: ::core::any::type_name::<#payload>,
                sensitive: <#payload as ::cerebra::Payload>::sensitive_keys,
                steps: ::cerebra::__private::steps::<#ident>,
                queue: #queue_const,
                job: #job_name,
            }
        }
    })
}

/// `#[cerebra::workflow(queued)]`: the whole workflow as one job (ADR 0004). Opt-in, since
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
    let job_doc = format!("The job that runs the [`{ident}`] workflow in a worker.");
    let items = quote! {
        #[doc = #job_doc]
        #[derive(::laravel::queue::Queueable)]
        pub struct #job {
            /// The payload, its sensitive values encrypted (ADR 0002 D5).
            pub payload: ::cerebra::Stored<#payload>,
        }

        #[::laravel::queue::job(#(#job_options),*)]
        impl #job {
            async fn handle(self) -> ::laravel::Result<()> {
                ::cerebra::__private::run_dispatched::<#ident>(self.payload.0).await
            }
        }

        impl #ident {
            /// Validate the payload and queue the whole workflow as one job, on the workflow's
            /// queue; a worker runs it like `run`.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the queue's error.
            pub async fn dispatch(payload: #payload) -> ::laravel::Result<::cerebra::JobId> {
                ::cerebra::__private::dispatch_workflow::<Self, _, _>(payload, |payload| {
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

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn a_workflow_gets_a_name_run_and_step() {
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
        assert!(output.contains("StepKind :: Workflow"), "{output}");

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
    fn a_queued_workflow_gets_a_job_and_dispatch() {
        let output = expand(
            quote!(queued, queue = "workflows", name = "orders.place"),
            quote!(
                struct Place;
            ),
        )
        .unwrap()
        .to_string();
        assert!(output.contains("pub struct PlaceJob"), "{output}");
        assert!(
            output.contains("job (name = \"orders.place\" , queue = \"workflows\")"),
            "{output}"
        );
        assert!(output.contains("pub async fn dispatch"), "{output}");
        assert!(output.contains("const QUEUE : :: core :: option :: Option < & 'static str > = :: core :: option :: Option :: Some (\"workflows\")"), "{output}");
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
    fn invalid_workflows_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(retries = 3),
                quote!(
                    struct W;
                ),
                "expected `name` or `queue` or `queued`",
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
