//! `#[cerebra::action]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{FnArg, Ident, ItemFn, Pat, ReturnType, Type, Visibility};

use crate::options;

/// Options of `#[cerebra::action]`. `queue`, `delay` and `name` are for queued actions (ADR
/// 0004); `tries`, `backoff` and `timeout` apply to a queued action's job and to the action's
/// step in a durable workflow (ADR 0005 D6).
const OPTIONS: &[&str] = &[
    "run_if", "queued!", "queue", "delay", "tries", "backoff", "timeout", "name",
];
const QUEUED_ONLY: &[&str] = &["queue", "delay", "name"];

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
        Some(Queuing::new(&options, ident)?)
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
    let queued_exports = queuing.as_ref().map(|queuing| queuing.exports(&module_vis));
    let queued_info = options::option_tokens(queuing.as_ref().map(|queuing| queuing.info(&queue)).as_ref());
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
    for key in ["timeout", "delay"] {
        if let Some(option) = options.value(key) {
            let value = &option.value;
            let setter = format_ident!("__{key}");
            setters.push(quote_spanned! {value.span()=>
                .#setter(|| {
                    #[allow(unused_imports)]
                    use ::laravel::time::ToSpan as _;
                    ::core::convert::Into::<::cerebra::__private::ZonedDateTimeArithmetic>::into(#value)
                })
            });
        }
    }
    quote!(#(#setters)*)
}

/// What a queued action adds: a concrete job, and the functions that queue it (ADR 0004).
struct Queuing {
    job: Ident,
    enqueue: Ident,
    prepare: Ident,
    push: Ident,
    dispatch: Ident,
    job_options: Vec<TokenStream>,
    delay: Option<TokenStream>,
}

impl Queuing {
    fn new(options: &options::Options, ident: &Ident) -> syn::Result<Self> {
        let mut job_options = Vec::new();
        if let Some(option) = options.value("name") {
            let name = options::string(option)?;
            job_options.push(quote!(name = #name));
        }
        if let Some(option) = options.value("queue") {
            let queue = options::string(option)?;
            job_options.push(quote!(queue = #queue));
        }
        for key in ["tries", "backoff", "timeout"] {
            if let Some(option) = options.value(key) {
                let (path, value) = (&option.path, &option.value);
                job_options.push(quote!(#path = #value));
            }
        }
        let delay = options.value("delay").map(|option| {
            let delay = &option.value;
            quote_spanned! {delay.span()=>
                .delay({
                    #[allow(unused_imports)]
                    use ::laravel::time::ToSpan as _;
                    #delay
                })
            }
        });
        let pascal: String = ident
            .to_string()
            .split('_')
            .map(|word| {
                let mut letters = word.chars();
                letters
                    .next()
                    .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                    .unwrap_or_default()
            })
            .collect();
        Ok(Self {
            job: format_ident!("{pascal}Job"),
            enqueue: format_ident!("__cerebra_enqueue_{ident}"),
            prepare: format_ident!("__cerebra_prepare_{ident}"),
            push: format_ident!("__cerebra_push_{ident}"),
            dispatch: format_ident!("__cerebra_dispatch_{ident}"),
            job_options,
            delay,
        })
    }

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
            job,
            enqueue,
            prepare,
            push,
            dispatch,
            job_options,
            delay,
        } = self;
        let job_doc = format!("The job that runs the queued action [`{ident}`](fn@{ident}) in a worker.");
        quote! {
            #[doc = #job_doc]
            #[derive(::laravel::queue::Queueable)]
            #vis struct #job {
                /// The payload, its sensitive values encrypted (ADR 0002 D5).
                pub payload: ::cerebra::Stored<#payload>,
                /// The run that queued the action, resumed while it runs.
                #[serde(default)]
                pub run: ::core::option::Option<::cerebra::CurrentRun>,
            }

            // `handle` takes no services: they are resolved inside `run_queued`, so a failing
            // service is redacted and reported like the action's own error (ADR 0004 D7).
            #[::laravel::queue::job(#(#job_options),*)]
            impl #job {
                async fn handle(self) -> ::laravel::Result<()> {
                    let payload = self.payload.0;
                    ::cerebra::__private::run_queued(#ident::NAME, &payload, self.run, async {
                        #(#resolve)*
                        ::cerebra::__private::IntoFlow::into_flow(#ident(&payload, #(#names),*).await)
                    })
                    .await
                }
            }

            /// Emit `ActionQueued`, then build the job, before anything reaches the queue
            /// (ADR 0004 D6). Its queue: its own, or else the running workflow's.
            #[doc(hidden)]
            async fn #prepare(
                payload: &#payload,
            ) -> ::laravel::Result<(#job, ::core::option::Option<&'static str>)> {
                let queue: ::core::option::Option<&'static str> =
                    #queue.or_else(::cerebra::__private::fallback_queue);
                ::cerebra::__private::queued(#ident::NAME, payload, queue).await?;
                let job = #job {
                    payload: ::cerebra::Stored(::core::clone::Clone::clone(payload)),
                    run: ::cerebra::__private::origin(),
                };
                ::core::result::Result::Ok((job, queue))
            }

            /// Hand the job to Laravel's queue.
            #[doc(hidden)]
            async fn #push(
                job: #job,
                queue: ::core::option::Option<&'static str>,
            ) -> ::laravel::Result<::cerebra::JobId> {
                let pending = job.dispatch();
                let pending = match queue {
                    ::core::option::Option::Some(queue) => pending.on_queue(queue),
                    ::core::option::Option::None => pending,
                };
                pending #delay .await
            }

            /// The workflow step: queue the job in the root run's outbox, pushed after commit.
            #[doc(hidden)]
            #[allow(dead_code)]
            fn #enqueue<'a>(
                payload: &'a mut #payload,
            ) -> ::cerebra::BoxFuture<'a, ::laravel::Result<::cerebra::Flow>> {
                ::std::boxed::Box::pin(async move {
                    let (job, queue) = #prepare(&*payload).await?;
                    ::cerebra::__private::defer(::std::boxed::Box::new(
                        move || -> ::cerebra::BoxFuture<'static, ::laravel::Result<::cerebra::JobId>> {
                            ::std::boxed::Box::pin(#push(job, queue))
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
                let send = async {
                    let (job, queue) = #prepare(&payload).await?;
                    #push(job, queue).await
                };
                ::cerebra::__private::dispatch_action(#step(), &payload, send).await
            }
        }
    }

    /// The registry's `QueuedInfo` for the action.
    fn info(&self, queue: &TokenStream) -> TokenStream {
        let job = &self.job;
        quote! {
            ::cerebra::registry::QueuedInfo {
                job: <#job as ::laravel::queue::Job>::NAME,
                queue: #queue,
            }
        }
    }

    fn exports(&self, module_vis: &TokenStream) -> TokenStream {
        let Self { job, dispatch, .. } = self;
        quote! {
            /// The job that runs this action in a worker.
            #[allow(unused_imports)]
            #module_vis use super::#job as Job;

            /// Queue this action on its own.
            #[allow(unused_imports)]
            #module_vis use super::#dispatch as dispatch;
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
                delay = 10.minutes(),
                tries = 3,
                backoff = [1.seconds()],
                timeout = 30.seconds(),
                name = "mail.send"
            ),
            quote!(
                pub async fn send_receipt(order: &Order, mailer: Inject<Mailer>) {}
            ),
        );
        assert!(output.contains("pub struct SendReceiptJob"), "{output}");
        assert!(
            output.contains(
                "job (name = \"mail.send\" , queue = \"mail\" , tries = 3 , backoff = [1 . seconds ()] , timeout = 30 . seconds ())"
            ),
            "{output}"
        );
        assert!(output.contains(". delay ({"), "{output}");
        assert!(
            output.contains(
                "Step :: __queued (send_receipt :: NAME , __cerebra_enqueue_send_receipt , __cerebra_call_send_receipt)"
            ),
            "{output}"
        );
        for setter in [". __tries (3)", ". __backoff (||", ". __timeout (||", ". __delay (||"] {
            assert!(output.contains(setter), "{setter}: {output}");
        }
        assert!(output.contains("Some (\"mail\") . or_else"), "{output}");
        assert!(output.contains("use super :: SendReceiptJob as Job"), "{output}");
        assert!(output.contains("async fn handle (self)"), "{output}");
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
        assert!(plain.contains("None . or_else"), "{plain}");
        assert!(!plain.contains(". delay"), "{plain}");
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
