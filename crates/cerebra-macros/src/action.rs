//! `#[cerebra::action]`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{FnArg, Ident, ItemFn, Pat, ReturnType, Type, Visibility};

use crate::options;

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let options = options::parse(attribute, &["run_if"], "action")?;
    let function: ItemFn = syn::parse2(item)?;
    let signature = &function.sig;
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

    let mut inputs = signature.inputs.iter();
    let (payload, mutable) = payload(inputs.next(), signature)?;
    // The macro's own bindings, so a user's `_service` isn't "used" by the expansion.
    let mut names = Vec::new();
    let mut types = Vec::new();
    for (index, input) in inputs.enumerate() {
        let (_, ty) = parameter(input)?;
        names.push(format_ident!("__cerebra_{index}"));
        types.push(ty);
    }

    let ident = &signature.ident;
    let vis = &function.vis;
    let module_vis = reexported(vis);
    let pass = if mutable { quote!(payload) } else { quote!(&*payload) };
    let run_if = options.first().map(|option| {
        let predicate = &option.value;
        quote_spanned!(predicate.span()=> .run_if(#predicate))
    });
    let conditional = run_if.is_some();
    // Spanned at each parameter's type, so an unresolvable type is reported once, there.
    let resolve = types.iter().zip(&names).map(
        |(ty, name)| quote_spanned!(ty.span()=> let #name = <#ty as ::cerebra::__private::Resolve>::resolve().await?;),
    );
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
    let doc = format!("Cerebra companion of the [`{ident}`](fn@super::{ident}) action.");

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
            ::cerebra::Step::__new(#ident::NAME, ::cerebra::StepKind::Action, #call) #run_if
        }

        /// Run the action on its own: validate the payload, check `run_if`, and emit the
        /// action's events.
        ///
        /// # Errors
        ///
        /// Returns `cerebra::Error::InvalidPayload` when the payload fails validation, and
        /// otherwise the action's own error.
        #[doc(hidden)]
        #[allow(dead_code)]
        #vis async fn #run(payload: &mut #payload) -> ::laravel::Result<::cerebra::Flow> {
            ::cerebra::__private::run_action(#step(), payload).await
        }

        #[doc = #doc]
        #vis mod #ident {
            /// The action's stable name: its module path.
            pub const NAME: &str = ::core::module_path!();

            /// This action as a workflow step.
            #[allow(unused_imports)]
            #module_vis use super::#step as step;

            /// Run this action on its own: validate the payload, check `run_if`, and emit the
            /// action's events.
            #[allow(unused_imports)]
            #module_vis use super::#run as run;
        }

        ::cerebra::__private::inventory::submit! {
            ::cerebra::registry::ActionInfo {
                name: ::core::stringify!(#ident),
                path: #ident::NAME,
                payload: ::core::any::type_name::<#payload>,
                sensitive: <#payload as ::cerebra::Payload>::sensitive_keys,
                conditional: #conditional,
                services: &[#(::core::stringify!(#types)),*],
            }
        }
    })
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
    fn invalid_actions_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(queued = true),
                quote!(
                    async fn a(p: &mut P) {}
                ),
                "expected `run_if`",
            ),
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
