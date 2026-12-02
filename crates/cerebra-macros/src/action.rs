//! `#[cerebra::action]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{FnArg, Ident, ItemFn, Pat, ReturnType, Type, Visibility};

use crate::options;

/// Options of `#[cerebra::action]`. `QUEUED_ONLY` are for queued actions (ADR 0004, ADR 0008
/// D1); `tries`, `backoff` and `timeout` apply to a queued action's job and to the action's
/// step in a durable workflow (ADR 0005 D6).
const OPTIONS: &[&str] = &[
    "run_if",
    "queued!",
    "queue",
    "connection",
    "delay",
    "tries",
    "backoff",
    "timeout",
    "retry_for",
    "max_errors",
    "debounce_for",
    "debounce_id",
    "max_wait",
    "name",
];
const QUEUED_ONLY: &[&str] = &[
    "queue",
    "connection",
    "delay",
    "retry_for",
    "max_errors",
    "debounce_for",
    "debounce_id",
    "max_wait",
    "name",
];

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let options = options::parse(attribute, OPTIONS, "action")?;
    let function: ItemFn = syn::parse2(item)?;
    let signature = &function.sig;
    checked(signature)?;
    let mut inputs = signature.inputs.iter();
    let (payload, mutable) = payload(inputs.next(), signature)?;
    let queued = options.flag("queued").is_some();
    queued_options(&options, signature, queued, mutable)?;
    let (names, types, resolve) = services(inputs)?;

    let ident = &signature.ident;
    let vis = &function.vis;
    let module_vis = reexported(vis);
    let pass = if mutable { quote!(payload) } else { quote!(&*payload) };
    let run_if = options.value("run_if").map(|option| {
        let predicate = &option.value;
        quote_spanned!(predicate.span()=> .run_if(#predicate))
    });
    let conditional = run_if.is_some();
    let durable = durable_options(&options);
    let call_output = match &signature.output {
        ReturnType::Default => quote!(()),
        ReturnType::Type(_, output) => quote!(#output),
    };
    let into_flow = quote_spanned! {call_output.span()=>
        ::cerebra::__private::IntoFlow::into_flow(#ident(#pass, #(#names),*).await)
    };
    let call = format_ident!("__cerebra_call_{ident}");
    let step = format_ident!("__cerebra_step_{ident}");
    let run = format_ident!("__cerebra_run_{ident}");
    let inline = format_ident!("__cerebra_inline_{ident}");
    let doc = format!("Cerebra companion of the [`{ident}`](fn@super::{ident}) action.");

    let queue = options::option_tokens(options.value("queue").map(options::string).transpose()?.as_ref());
    let queuing = if queued {
        Some(Queuing::new(&options, ident, payload)?)
    } else {
        None
    };
    let new_step = if let Some(queuing) = &queuing {
        let enqueue = &queuing.enqueue;
        quote!(::cerebra::Step::__queued(#ident::NAME, #enqueue, #call))
    } else {
        quote!(::cerebra::Step::__new(#ident::NAME, ::cerebra::StepKind::Action, #call))
    };
    let queued_items = queuing
        .as_ref()
        .map(|queuing| queuing.items(vis, payload, ident, &names, &resolve, &queue, &step));
    let queued_exports = queuing.as_ref().map(|queuing| queuing.exports(&module_vis, ident));
    let queued_info = options::option_tokens(queuing.as_ref().map(|queuing| queuing.info(ident, &queue)).as_ref());
    let runner = format_ident!("__cerebra_runner_{ident}");
    let runner_item = runner_item(&runner, payload, &inline, queuing.as_ref());
    let registration = registration(ident, payload, conditional, &queued_info, &types, &runner);

    // Everything that names user code (payload, parameter types, `run_if`) is generated next
    // to the function, so paths resolve exactly as the user wrote them. The companion module
    // only re-exports it.
    Ok(quote! {
        #function

        #[doc(hidden)]
        #[allow(dead_code)]
        fn #call<'a>(
            payload: &'a mut #payload,
        ) -> ::cerebra::BoxFuture<'a, ::laravel::Result<::cerebra::Flow>> {
            ::std::boxed::Box::pin(async move {
                #(#resolve)*
                #into_flow
            })
        }

        /// The action as a workflow step.
        #[doc(hidden)]
        #[must_use]
        #[allow(dead_code)]
        #vis fn #step() -> ::cerebra::Step<#payload> {
            #new_step #durable #run_if
        }

        /// The action as a step that runs in this process, even for a queued action: `run`
        /// is Brain's `dispatchSync` (ADR 0004 D4).
        #[doc(hidden)]
        #[allow(dead_code)]
        fn #inline() -> ::cerebra::Step<#payload> {
            ::cerebra::Step::__new(#ident::NAME, ::cerebra::StepKind::Action, #call) #run_if
        }

        /// Run the action now, in this process: validate the payload, check `run_if`, and emit
        /// the action's events.
        ///
        /// # Errors
        ///
        /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
        /// otherwise the action's own error.
        #[doc(hidden)]
        #[allow(dead_code)]
        #vis async fn #run(payload: &mut #payload) -> ::laravel::Result<::cerebra::Flow> {
            ::cerebra::__private::run_action(#inline(), payload).await
        }

        #queued_items

        #runner_item

        #[doc = #doc]
        #vis mod #ident {
            /// The action's stable name: its module path.
            pub const NAME: &str = ::core::module_path!();

            /// This action as a workflow step.
            #[allow(unused_imports)]
            #module_vis use super::#step as step;

            /// Run this action now, in this process: validate the payload, check `run_if`, and
            /// emit the action's events.
            #[allow(unused_imports)]
            #module_vis use super::#run as run;

            #queued_exports
        }

        #registration
    })
}

/// The action's registry entry, for `cerebra:show` and `cerebra:run`.
fn registration(
    ident: &Ident,
    payload: &Type,
    conditional: bool,
    queued_info: &TokenStream,
    types: &[&Type],
    runner: &Ident,
) -> TokenStream {
    quote! {
        ::cerebra::__private::inventory::submit! {
            ::cerebra::registry::ActionInfo {
                name: ::core::stringify!(#ident),
                path: #ident::NAME,
                payload: ::core::any::type_name::<#payload>,
                sensitive: <#payload as ::cerebra::Payload>::sensitive_keys,
                conditional: #conditional,
                queued: #queued_info,
                services: &[#(::core::stringify!(#types)),*],
                fields: <#payload as ::cerebra::Payload>::__fields,
                runner: #runner,
            }
        }
    }
}

/// How `cerebra:run` runs the action, when its payload deserializes: autoref specialization
/// decides it here, where the payload type is known (ADR 0007). A queued action can also be
/// dispatched.
fn runner_item(runner: &Ident, payload: &Type, inline: &Ident, queuing: Option<&Queuing>) -> TokenStream {
    let dispatch = queuing.map_or_else(
        || quote!(::core::option::Option::None),
        |queuing| {
            let dispatch = &queuing.dispatch;
            quote! {
                ::core::option::Option::Some((
                    ::cerebra::registry::Dispatch::Queued,
                    (|payload: #payload| -> ::cerebra::BoxFuture<'static, ::laravel::Result<::std::string::String>> {
                        ::std::boxed::Box::pin(async move {
                            #dispatch(payload).await.map(|id| {
                                id.map_or_else(
                                    || ::std::borrow::ToOwned::to_owned("skipped: run_if returned false"),
                                    |id| ::std::string::ToString::to_string(&id),
                                )
                            })
                        })
                    }) as ::cerebra::__private::Sender<#payload>,
                ))
            }
        },
    );
    quote! {
        #[doc(hidden)]
        #[allow(dead_code)]
        fn #runner() -> ::core::option::Option<::cerebra::registry::Runner> {
            #[allow(unused_imports)]
            use ::cerebra::__private::{Decodable as _, NotDecodable as _};
            let decode = (&::cerebra::__private::Probe::<#payload>::new()).decoder()?;
            ::core::option::Option::Some(::cerebra::__private::action_runner(#inline, decode, #dispatch))
        }
    }
}

/// The parameters after the payload: the macro's own bindings (so a user's `_service` isn't
/// "used" by the expansion), their types, and the statements resolving them through
/// `cerebra::Resolve`, spanned at each type so an unresolvable one is reported once, there.
fn services<'a>(inputs: impl Iterator<Item = &'a FnArg>) -> syn::Result<(Vec<Ident>, Vec<&'a Type>, Vec<TokenStream>)> {
    let mut names = Vec::new();
    let mut types = Vec::new();
    let mut resolve = Vec::new();
    for (index, input) in inputs.enumerate() {
        let (_, ty) = parameter(input)?;
        let name = format_ident!("__cerebra_{index}");
        resolve.push(quote_spanned!(ty.span()=> let #name = <#ty as ::cerebra::__private::Resolve>::resolve().await?;));
        names.push(name);
        types.push(ty);
    }
    Ok((names, types, resolve))
}

/// An action is a non-generic `async fn`.
fn checked(signature: &syn::Signature) -> syn::Result<()> {
    if signature.asyncness.is_none() {
        return Err(syn::Error::new_spanned(
            signature.fn_token,
            "an action is an `async fn`",
        ));
    }
    if !signature.generics.params.is_empty() || signature.generics.where_clause.is_some() {
        return Err(syn::Error::new_spanned(
            &signature.generics,
            "an action can't be generic: it takes a concrete payload type (ADR 0001)",
        ));
    }
    Ok(())
}

/// A queued action reads its payload (`&P`); the queue options need `queued`.
fn queued_options(
    options: &options::Options,
    signature: &syn::Signature,
    queued: bool,
    mutable: bool,
) -> syn::Result<()> {
    if queued && mutable {
        return Err(syn::Error::new_spanned(
            &signature.inputs[0],
            "a queued action takes its payload as `&Payload`: it runs later, in a worker, on its own copy",
        ));
    }
    if !queued && let Some(option) = QUEUED_ONLY.iter().find_map(|key| options.value(key)) {
        let key = option.path.get_ident().map(ToString::to_string).unwrap_or_default();
        return Err(syn::Error::new_spanned(
            &option.path,
            format!("`{key}` is an option of queued actions: add `queued`"),
        ));
    }
    debouncing(options)
}

/// `max_wait` and `debounce_id` refine `debounce_for`, as Laravel's own `#[job]` requires
/// (`laravel-rust-queue-macros-0.1.4/src/job.rs`). A `delay` with `debounce_for` is allowed: it
/// replaces the wait, and the dispatch is still debounced (`queue/debounce.rs`, `claim`).
fn debouncing(options: &options::Options) -> syn::Result<()> {
    let debounced = options.value("debounce_for").is_some();
    for (key, message) in [
        (
            "max_wait",
            "`max_wait` limits how long a debounced dispatch waits: add `debounce_for`",
        ),
        (
            "debounce_id",
            "`debounce_id` tells a debounced action's dispatches apart: add `debounce_for`",
        ),
    ] {
        if !debounced && let Some(option) = options.value(key) {
            return Err(syn::Error::new_spanned(&option.path, message));
        }
    }
    Ok(())
}

/// The durable step's options: `tries`, `backoff`, `timeout` and a queued action's `delay`,
/// as Laravel's step and sleep take them (ADR 0005 D6). Each value is evaluated when the step
/// runs, with `laravel::time::ToSpan` in scope, as in a job's attribute.
fn durable_options(options: &options::Options) -> TokenStream {
    let mut setters = Vec::new();
    if let Some(option) = options.value("tries") {
        let tries = &option.value;
        setters.push(quote_spanned!(tries.span()=> .__tries(#tries)));
    }
    if let Some(option) = options.value("backoff") {
        let delays: Vec<&syn::Expr> = match &option.value {
            syn::Expr::Array(array) => array.elems.iter().collect(),
            delay => vec![delay],
        };
        let value = &option.value;
        setters.push(quote_spanned! {value.span()=>
            .__backoff(|| {
                #[allow(unused_imports)]
                use ::laravel::time::ToSpan as _;
                ::std::vec![#(::core::convert::Into::<::cerebra::__private::ZonedDateTimeArithmetic>::into(#delays)),*]
            })
        });
    }
    // A timeout is a span; a delay is a span or a time, which a durable run sleeps until
    // (ADR 0008 D1).
    for (key, target) in [
        ("timeout", quote!(::cerebra::__private::ZonedDateTimeArithmetic)),
        ("delay", quote!(::cerebra::__private::Delay)),
    ] {
        if let Some(option) = options.value(key) {
            let value = &option.value;
            let setter = format_ident!("__{key}");
            setters.push(quote_spanned! {value.span()=>
                .#setter(|| {
                    #[allow(unused_imports)]
                    use ::laravel::time::ToSpan as _;
                    ::core::convert::Into::<#target>::into(#value)
                })
            });
        }
    }
    quote!(#(#setters)*)
}

/// What a queued action adds: a concrete job in the action's companion module, and the
/// functions that queue it (ADR 0004, ADR 0008 D1 and D2).
struct Queuing {
    alias: Ident,
    handle: Ident,
    defaults: Ident,
    enqueue: Ident,
    prepare: Ident,
    dispatch: Ident,
    dispatch_with: Ident,
    debounce: Option<Ident>,
    /// `#[job(..)]`'s options. Values that are expressions are evaluated by `helpers`, next to
    /// the function, so they resolve as the user wrote them; only literals go into the module.
    job_options: Vec<TokenStream>,
    helpers: Vec<TokenStream>,
    connection: TokenStream,
    delay: TokenStream,
}

/// A job's `tries` or `max_errors`: Laravel's `#[job]` takes only a whole number of at least 1
/// (`laravel-rust-queue-macros-0.1.4/src/job.rs`, `count`). Checked here, so the error points at
/// the value and isn't followed by errors about the job Laravel then doesn't generate.
fn count(option: &syn::MetaNameValue) -> syn::Result<&syn::LitInt> {
    if let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Int(count),
        ..
    }) = &option.value
        && count.base10_parse::<u32>().is_ok_and(|count| count > 0)
    {
        return Ok(count);
    }
    let key = option.path.get_ident().map(ToString::to_string).unwrap_or_default();
    Err(syn::Error::new_spanned(
        &option.value,
        format!("`{key}` is a whole number of at least 1, such as `{key} = 3`"),
    ))
}

/// `fn name() -> ZonedDateTimeArithmetic`, evaluating `value` with `ToSpan` in scope, as in a
/// job's attribute.
fn span_helper(name: &Ident, value: &syn::Expr) -> TokenStream {
    quote_spanned! {value.span()=>
        #[doc(hidden)]
        #[allow(dead_code)]
        fn #name() -> ::cerebra::__private::ZonedDateTimeArithmetic {
            #[allow(unused_imports)]
            use ::laravel::time::ToSpan as _;
            ::core::convert::Into::<::cerebra::__private::ZonedDateTimeArithmetic>::into(#value)
        }
    }
}

impl Queuing {
    fn new(options: &options::Options, ident: &Ident, payload: &Type) -> syn::Result<Self> {
        let mut job_options = Vec::new();
        let mut helpers = Vec::new();
        for key in ["name", "queue"] {
            if let Some(option) = options.value(key) {
                let (path, value) = (&option.path, options::string(option)?);
                job_options.push(quote!(#path = #value));
            }
        }
        for key in ["tries", "max_errors"] {
            if let Some(option) = options.value(key) {
                let (path, value) = (&option.path, count(option)?);
                job_options.push(quote!(#path = #value));
            }
        }
        if let Some(option) = options.value("backoff") {
            let delays: Vec<&syn::Expr> = match &option.value {
                syn::Expr::Array(array) => array.elems.iter().collect(),
                delay => vec![delay],
            };
            let mut calls = Vec::new();
            for (index, delay) in delays.into_iter().enumerate() {
                let helper = format_ident!("__cerebra_backoff_{ident}_{index}");
                helpers.push(span_helper(&helper, delay));
                calls.push(quote!(super::#helper()));
            }
            let path = &option.path;
            job_options.push(quote!(#path = [#(#calls),*]));
        }
        for key in ["timeout", "retry_for", "debounce_for", "max_wait"] {
            if let Some(option) = options.value(key) {
                let helper = format_ident!("__cerebra_{key}_{ident}");
                helpers.push(span_helper(&helper, &option.value));
                let path = &option.path;
                job_options.push(quote!(#path = super::#helper()));
            }
        }
        // A debounced job carries its ID, computed at dispatch, where the route is known
        // (ADR 0008 D1): a keyed digest of `debounce_id`, or of `""`, Laravel's default ID.
        let debounce = options.value("debounce_for").map(|_| {
            let helper = format_ident!("__cerebra_debounce_id_{ident}");
            let id = options.value("debounce_id").map_or_else(
                || quote!(|_: &#payload| ""),
                |option| {
                    let id = &option.value;
                    quote_spanned!(id.span()=> #id)
                },
            );
            helpers.push(quote! {
                #[doc(hidden)]
                fn #helper(
                    payload: &#payload,
                    options: &::cerebra::DispatchOptions,
                ) -> ::laravel::Result<::std::string::String> {
                    ::cerebra::__private::debounce_key(payload, options, #id)
                }
            });
            helper
        });
        let connection = options::option_tokens(options.value("connection").map(options::string).transpose()?.as_ref());
        let delay = options::option_tokens(
            options
                .value("delay")
                .map(|option| {
                    let delay = &option.value;
                    quote_spanned! {delay.span()=>
                        {
                            #[allow(unused_imports)]
                            use ::laravel::time::ToSpan as _;
                            ::core::convert::Into::<::cerebra::__private::Delay>::into(#delay)
                        }
                    }
                })
                .as_ref(),
        );
        Ok(Self {
            alias: format_ident!("__cerebra_payload_{ident}"),
            handle: format_ident!("__cerebra_handle_{ident}"),
            defaults: format_ident!("__cerebra_defaults_{ident}"),
            enqueue: format_ident!("__cerebra_enqueue_{ident}"),
            prepare: format_ident!("__cerebra_prepare_{ident}"),
            dispatch: format_ident!("__cerebra_dispatch_{ident}"),
            dispatch_with: format_ident!("__cerebra_dispatch_with_{ident}"),
            debounce,
            job_options,
            helpers,
            connection,
            delay,
        })
    }

    /// The items next to the function: everything that names user code.
    #[allow(clippy::too_many_arguments, reason = "the pieces of the action it generates from")]
    fn items(
        &self,
        vis: &Visibility,
        payload: &Type,
        ident: &Ident,
        names: &[Ident],
        resolve: &[TokenStream],
        queue: &TokenStream,
        step: &Ident,
    ) -> TokenStream {
        let Self {
            alias,
            handle,
            defaults,
            enqueue,
            prepare,
            dispatch,
            dispatch_with,
            helpers,
            connection,
            delay,
            debounce,
            ..
        } = self;
        let (debounce_key, debounce_field) = debounce
            .as_ref()
            .map(|helper| (quote!(let debounce = #helper(payload, &options)?;), quote!(debounce,)))
            .unzip();
        quote! {
            #[doc(hidden)]
            #[allow(non_camel_case_types, dead_code)]
            type #alias = #payload;

            #(#helpers)*

            /// The job's work in a worker. Services are resolved inside `run_queued`, so a
            /// failing service is redacted and reported like the action's own error (ADR 0004 D7).
            #[doc(hidden)]
            async fn #handle(job: #ident::Job) -> ::laravel::Result<()> {
                let payload = job.payload.0;
                ::cerebra::__private::run_queued(#ident::NAME, &payload, job.run, async {
                    #(#resolve)*
                    ::cerebra::__private::IntoFlow::into_flow(#ident(&payload, #(#names),*).await)
                })
                .await
            }

            /// The dispatch options the attribute gives: its connection, its queue or else the
            /// running workflow's, and its delay.
            #[doc(hidden)]
            fn #defaults() -> ::cerebra::DispatchOptions {
                ::cerebra::__private::dispatch_defaults(#connection, #queue, #delay)
            }

            /// Emit `ActionQueued`, then build the job, before anything reaches the queue
            /// (ADR 0004 D6).
            #[doc(hidden)]
            async fn #prepare(
                payload: &#payload,
                options: ::cerebra::DispatchOptions,
            ) -> ::laravel::Result<(#ident::Job, ::cerebra::DispatchOptions)> {
                ::cerebra::__private::check_route(payload, &options)?;
                #debounce_key
                ::cerebra::__private::queued(#ident::NAME, payload, &options).await?;
                let job = #ident::Job {
                    payload: ::cerebra::Stored(::core::clone::Clone::clone(payload)),
                    run: ::cerebra::__private::origin(),
                    #debounce_field
                };
                ::core::result::Result::Ok((job, options))
            }

            /// The workflow step: queue the job in the root run's outbox, pushed after commit.
            #[doc(hidden)]
            #[allow(dead_code)]
            fn #enqueue<'a>(
                payload: &'a mut #payload,
            ) -> ::cerebra::BoxFuture<'a, ::laravel::Result<::cerebra::Flow>> {
                ::std::boxed::Box::pin(async move {
                    let (job, options) = #prepare(&*payload, #defaults()).await?;
                    ::cerebra::__private::defer(::std::boxed::Box::new(
                        move || -> ::cerebra::BoxFuture<'static, ::laravel::Result<::cerebra::JobId>> {
                            ::cerebra::__private::send(job, options)
                        },
                    ));
                    ::core::result::Result::Ok(::cerebra::Flow::Continue)
                })
            }

            /// Queue the action on its own: validate the payload and check `run_if` first;
            /// `None` when `run_if` skipped it.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the queue's error.
            #[doc(hidden)]
            #[allow(dead_code)]
            #vis async fn #dispatch(
                payload: #payload,
            ) -> ::laravel::Result<::core::option::Option<::cerebra::JobId>> {
                #dispatch_with(payload, |options| options).await
            }

            /// Like `dispatch`, with this dispatch's connection, queue or delay: `options`
            /// receives the action's own and returns the ones to use, as in
            /// `dispatch_with(payload, |options| options.on_queue("urgent"))`. It runs after
            /// validation and `run_if`.
            ///
            /// # Errors
            ///
            /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
            /// otherwise the queue's error.
            #[doc(hidden)]
            #[allow(dead_code)]
            #vis async fn #dispatch_with(
                payload: #payload,
                options: impl ::core::ops::FnOnce(::cerebra::DispatchOptions) -> ::cerebra::DispatchOptions,
            ) -> ::laravel::Result<::core::option::Option<::cerebra::JobId>> {
                let send = async {
                    let (job, options) = #prepare(&payload, options(#defaults())).await?;
                    ::cerebra::__private::send(job, options).await
                };
                ::cerebra::__private::dispatch_action(#step(), &payload, send).await
            }
        }
    }

    /// The registry's `QueuedInfo` for the action.
    fn info(&self, ident: &Ident, queue: &TokenStream) -> TokenStream {
        let connection = &self.connection;
        quote! {
            ::cerebra::registry::QueuedInfo {
                job: <#ident::Job as ::laravel::queue::Job>::NAME,
                connection: #connection,
                queue: #queue,
            }
        }
    }

    /// The items in the companion module: the job, named `Job` there, so it can't clash with a
    /// type of the function's module (ADR 0008 D2), and the dispatch functions.
    fn exports(&self, module_vis: &TokenStream, ident: &Ident) -> TokenStream {
        let Self {
            alias,
            handle,
            dispatch,
            dispatch_with,
            debounce,
            job_options,
            ..
        } = self;
        let job_doc = format!("The job that runs the queued action [`{ident}`](fn@super::{ident}) in a worker.");
        let (debounce, debounce_field) = debounce
            .as_ref()
            .map(|_| {
                (
                    quote! {
                        fn debounce_id(&self) -> ::std::string::String {
                            ::core::clone::Clone::clone(&self.debounce)
                        }
                    },
                    quote! {
                        /// The debounce ID of this dispatch, as Laravel stores it: a keyed
                        /// digest, never the ID itself (ADR 0008 D1).
                        #[serde(default)]
                        pub debounce: ::std::string::String,
                    },
                )
            })
            .unzip();
        quote! {
            #[doc = #job_doc]
            #[derive(::laravel::queue::Queueable)]
            pub struct Job {
                /// The payload, its sensitive values encrypted (ADR 0002 D5).
                pub payload: ::cerebra::Stored<super::#alias>,
                /// The run that queued the action, resumed while it runs.
                #[serde(default)]
                pub run: ::core::option::Option<::cerebra::CurrentRun>,
                #debounce_field
            }

            #[::laravel::queue::job(#(#job_options),*)]
            impl Job {
                async fn handle(self) -> ::laravel::Result<()> {
                    super::#handle(self).await
                }

                #debounce
            }

            /// Queue this action on its own.
            #[allow(unused_imports)]
            #module_vis use super::#dispatch as dispatch;

            /// Queue this action on its own, with this dispatch's connection, queue or delay.
            #[allow(unused_imports)]
            #module_vis use super::#dispatch_with as dispatch_with;
        }
    }
}

/// The visibility, seen from inside the companion module, that matches `vis` seen from the
/// function's own module.
fn reexported(vis: &Visibility) -> TokenStream {
    match vis {
        Visibility::Public(_) => quote!(#vis),
        Visibility::Inherited => quote!(pub(super)),
        Visibility::Restricted(restricted) => {
            let path = &restricted.path;
            let first = path.segments.first().map(|segment| segment.ident.to_string());
            match first.as_deref() {
                Some("crate") => quote!(#vis),
                Some("self") => {
                    let rest = path.segments.iter().skip(1);
                    quote!(pub(in super #(::#rest)*))
                }
                _ => quote!(pub(in super::#path)),
            }
        }
    }
}

/// The payload parameter: `&mut P` or `&P`.
fn payload<'a>(input: Option<&'a FnArg>, signature: &syn::Signature) -> syn::Result<(&'a Type, bool)> {
    let message = "an action takes its payload first, as `payload: &mut Payload` or `payload: &Payload`";
    match input {
        Some(FnArg::Typed(typed)) => match &*typed.ty {
            Type::Reference(reference) => Ok((&reference.elem, reference.mutability.is_some())),
            other => Err(syn::Error::new_spanned(other, message)),
        },
        Some(FnArg::Receiver(receiver)) => Err(syn::Error::new_spanned(receiver, message)),
        None => Err(syn::Error::new_spanned(&signature.ident, message)),
    }
}

/// A parameter after the payload, resolved through `cerebra::Resolve`.
///
/// syn only accepts `self` first, where [`payload`] rejects it, so `input` is typed here.
fn parameter(input: &FnArg) -> syn::Result<(&Ident, &Type)> {
    if let FnArg::Typed(typed) = input
        && let Pat::Ident(pattern) = &*typed.pat
    {
        return Ok((&pattern.ident, &typed.ty));
    }
    Err(syn::Error::new_spanned(input, "give this parameter a plain name"))
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn expanded(attribute: TokenStream, item: TokenStream) -> String {
        expand(attribute, item).unwrap().to_string()
    }

    fn error(attribute: TokenStream, item: TokenStream) -> String {
        expand(attribute, item).unwrap_err().to_string()
    }

    #[test]
    fn a_mutable_action_with_services_and_run_if() {
        let output = expanded(
            quote!(run_if = is_paid),
            quote!(
                pub async fn charge(payload: &mut Order, gateway: Inject<Gateway>) -> laravel::Result<Flow> {
                    todo!()
                }
            ),
        );
        assert!(output.contains("pub mod charge"), "{output}");
        assert!(
            output.contains("pub use super :: __cerebra_step_charge as step"),
            "{output}"
        );
        assert!(output.contains(". run_if (is_paid)"), "{output}");
        assert!(output.contains("conditional : true"), "{output}");
        assert!(
            output.contains("let __cerebra_0 = < Inject < Gateway > as :: cerebra :: __private :: Resolve >"),
            "{output}"
        );
        assert!(output.contains("into_flow (charge (payload , __cerebra_0)"), "{output}");
    }

    #[test]
    fn a_read_only_action_without_output() {
        let output = expanded(
            quote!(),
            quote!(
                async fn notify(payload: &Order) {}
            ),
        );
        assert!(output.contains("into_flow (notify (& * payload ,)"), "{output}");
        assert!(
            output.contains("pub (super) use super :: __cerebra_run_notify as run"),
            "{output}"
        );
        assert!(output.contains("conditional : false"), "{output}");
        assert!(output.contains("IntoFlow :: into_flow"), "{output}");
    }

    #[test]
    fn the_companion_module_re_exports_at_the_function_s_visibility() {
        for (vis, expected) in [
            (quote!(pub), "pub use"),
            (quote!(), "pub (super) use"),
            (quote!(pub(crate)), "pub (crate) use"),
            (quote!(pub(in crate::billing)), "pub (in crate :: billing) use"),
            (quote!(pub(super)), "pub (in super :: super) use"),
            (quote!(pub(in super::super)), "pub (in super :: super :: super) use"),
            (quote!(pub(self)), "pub (in super) use"),
            (quote!(pub(in self::inner)), "pub (in super :: inner) use"),
        ] {
            let output = expanded(quote!(), quote!(#vis async fn a(p: &mut P) {}));
            assert!(
                output.contains(&format!("{expected} super :: __cerebra_step_a as step")),
                "{vis}: {output}"
            );
        }
    }

    #[test]
    fn a_queued_action_gets_a_job_and_dispatch() {
        let output = expanded(
            quote!(
                queued,
                queue = "mail",
                connection = "redis",
                delay = 10.minutes(),
                tries = 3,
                max_errors = 2,
                backoff = [1.seconds(), 2.seconds()],
                timeout = 30.seconds(),
                retry_for = 1.hours(),
                name = "mail.send"
            ),
            quote!(
                pub async fn send_receipt(order: &Order, mailer: Inject<Mailer>) {}
            ),
        );
        assert!(!output.contains("SendReceiptJob"), "{output}");
        assert!(
            output.contains("pub mod send_receipt { # [doc = r\" The action's stable name: its module path.\"]"),
            "{output}"
        );
        assert!(output.contains("pub struct Job"), "{output}");
        assert!(
            output.contains("Stored < super :: __cerebra_payload_send_receipt >"),
            "{output}"
        );
        assert!(
            output.contains("type __cerebra_payload_send_receipt = Order ;"),
            "{output}"
        );
        assert!(
            output.contains(
                "job (name = \"mail.send\" , queue = \"mail\" , tries = 3 , max_errors = 2 , \
                 backoff = [super :: __cerebra_backoff_send_receipt_0 () , super :: __cerebra_backoff_send_receipt_1 ()] , \
                 timeout = super :: __cerebra_timeout_send_receipt () , retry_for = super :: __cerebra_retry_for_send_receipt ())"
            ),
            "{output}"
        );
        for helper in [
            "fn __cerebra_backoff_send_receipt_1 ()",
            "fn __cerebra_timeout_send_receipt ()",
            "fn __cerebra_retry_for_send_receipt ()",
        ] {
            assert!(output.contains(helper), "{helper}: {output}");
        }
        assert!(
            output.contains("dispatch_defaults (:: core :: option :: Option :: Some (\"redis\") , :: core :: option :: Option :: Some (\"mail\") , :: core :: option :: Option :: Some ({"),
            "{output}"
        );
        assert!(
            output.contains(
                "Step :: __queued (send_receipt :: NAME , __cerebra_enqueue_send_receipt , __cerebra_call_send_receipt)"
            ),
            "{output}"
        );
        for setter in [". __tries (3)", ". __backoff (||", ". __timeout (||", ". __delay (||"] {
            assert!(output.contains(setter), "{setter}: {output}");
        }
        assert!(
            output.contains("pub use super :: __cerebra_dispatch_send_receipt as dispatch"),
            "{output}"
        );
        assert!(
            output.contains("pub use super :: __cerebra_dispatch_with_send_receipt as dispatch_with"),
            "{output}"
        );
        assert!(
            output.contains("super :: __cerebra_handle_send_receipt (self) . await"),
            "{output}"
        );
        assert!(
            output.contains("connection : :: core :: option :: Option :: Some (\"redis\")"),
            "{output}"
        );
        assert!(!output.contains("fn debounce_id"), "{output}");
        assert!(
            output.contains("let __cerebra_0 = < Inject < Mailer > as :: cerebra :: __private :: Resolve >"),
            "{output}"
        );

        let plain = expanded(
            quote!(queued),
            quote!(
                async fn notify(order: &Order) {}
            ),
        );
        assert!(plain.contains("job ()"), "{plain}");
        assert!(
            plain.contains("dispatch_defaults (:: core :: option :: Option :: None , :: core :: option :: Option :: None , :: core :: option :: Option :: None)"),
            "{plain}"
        );
    }

    #[test]
    fn a_debounced_action_gets_its_id_from_the_payload() {
        let output = expanded(
            quote!(
                queued,
                debounce_for = 10.seconds(),
                max_wait = 1.minutes(),
                debounce_id = |order: &Order| order.id,
                backoff = 5.seconds()
            ),
            quote!(
                pub async fn reindex(order: &Order) {}
            ),
        );
        assert!(
            output.contains(
                "job (backoff = [super :: __cerebra_backoff_reindex_0 ()] , debounce_for = super :: __cerebra_debounce_for_reindex () , \
                 max_wait = super :: __cerebra_max_wait_reindex ())"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "fn __cerebra_debounce_id_reindex (payload : & Order , options : & :: cerebra :: DispatchOptions ,)"
            ),
            "{output}"
        );
        assert!(
            output.contains("debounce_key (payload , options , | order : & Order | order . id)"),
            "{output}"
        );
        assert!(output.contains("pub debounce : :: std :: string :: String"), "{output}");
        assert!(
            output.contains("let debounce = __cerebra_debounce_id_reindex (payload , & options) ? ;"),
            "{output}"
        );
        assert!(
            output.contains("fn debounce_id (& self) -> :: std :: string :: String { :: core :: clone :: Clone :: clone (& self . debounce) }"),
            "{output}"
        );

        let default_id = expanded(
            quote!(queued, debounce_for = 10.seconds(), delay = 3.seconds()),
            quote!(
                pub async fn reindex(order: &Order) {}
            ),
        );
        assert!(
            default_id.contains("debounce_key (payload , options , | _ : & Order | \"\")"),
            "{default_id}"
        );
        assert!(
            default_id.contains("Into :: < :: cerebra :: __private :: Delay > :: into (3 . seconds ())"),
            "{default_id}"
        );
        let plain = expanded(
            quote!(queued),
            quote!(
                pub async fn notify(order: &Order) {}
            ),
        );
        assert!(!plain.contains("debounce"), "{plain}");
    }

    #[test]
    fn a_plain_action_takes_durable_step_options() {
        let output = expanded(
            quote!(tries = 5, backoff = 10.seconds(), timeout = 1.minutes()),
            quote!(
                async fn charge(order: &mut Order) {}
            ),
        );
        assert!(
            output.contains("StepKind :: Action , __cerebra_call_charge) . __tries (5)"),
            "{output}"
        );
        assert!(output.contains("(10 . seconds ())"), "{output}");
        assert!(output.contains(". __timeout (||"), "{output}");
        assert!(!output.contains(". __delay"), "{output}");
        assert!(!output.contains("ChargeJob"), "{output}");
    }

    #[test]
    fn invalid_queued_actions_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(retries = 3),
                quote!(
                    async fn a(p: &mut P) {}
                ),
                "expected `run_if` or `queued`",
            ),
            (
                quote!(queued),
                quote!(
                    async fn a(p: &mut P) {}
                ),
                "takes its payload as `&Payload`",
            ),
            (
                quote!(delay = 1),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`delay` is an option of queued actions",
            ),
            (
                quote!(queued, queue = 1),
                quote!(
                    async fn a(p: &P) {}
                ),
                "non-empty string",
            ),
            (
                quote!(queued, name = ""),
                quote!(
                    async fn a(p: &P) {}
                ),
                "non-empty string",
            ),
            (
                quote!(connection = "redis"),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`connection` is an option of queued actions",
            ),
            (
                quote!(queued, max_wait = 1.minutes()),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`max_wait` limits how long",
            ),
            (
                quote!(queued, debounce_id = |p: &P| 1),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`debounce_id` tells",
            ),
            (
                quote!(queued, tries = 0),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`tries` is a whole number of at least 1",
            ),
            (
                quote!(queued, max_errors = many),
                quote!(
                    async fn a(p: &P) {}
                ),
                "`max_errors` is a whole number of at least 1",
            ),
            (
                quote!(queued, connection = ""),
                quote!(
                    async fn a(p: &P) {}
                ),
                "non-empty string",
            ),
        ] {
            let error = error(attribute, item);
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    #[test]
    fn invalid_actions_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(),
                quote!(
                    struct A;
                ),
                "expected `fn`",
            ),
            (
                quote!(),
                quote!(
                    fn a(p: &mut P) {}
                ),
                "is an `async fn`",
            ),
            (
                quote!(),
                quote!(
                    async fn a<T>(p: &mut T) {}
                ),
                "can't be generic",
            ),
            (
                quote!(),
                quote!(
                    async fn a(p: &mut P)
                    where
                        P: Clone,
                    {
                    }
                ),
                "can't be generic",
            ),
            (
                quote!(),
                quote!(
                    async fn a() {}
                ),
                "takes its payload first",
            ),
            (
                quote!(),
                quote!(
                    async fn a(p: P) {}
                ),
                "takes its payload first",
            ),
            (
                quote!(),
                quote!(
                    async fn a(&self) {}
                ),
                "takes its payload first",
            ),
            (
                quote!(),
                quote!(
                    async fn a(p: &P, (x, y): (u8, u8)) {}
                ),
                "plain name",
            ),
            (
                quote!(),
                quote!(async fn a(p: &P, self) {}),
                "unexpected method receiver",
            ),
        ] {
            let error = error(attribute, item);
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }
}
