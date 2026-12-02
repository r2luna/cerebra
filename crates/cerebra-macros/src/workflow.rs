//! `#[cerebra::workflow]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Item, ItemStruct};

use crate::options;

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    let options = options::parse(attribute, &["name"], "workflow")?;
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
    let name = if let Some(option) = options.first() {
        let name = options::string(option)?;
        quote!(#name)
    } else {
        quote!(::core::concat!(
            ::core::module_path!(),
            "::",
            ::core::stringify!(#ident)
        ))
    };
    let payload = quote!(<#ident as ::cerebra::Workflow>::Payload);

    Ok(quote! {
        #structure

        impl ::cerebra::__private::Named for #ident {
            const NAME: &'static str = #name;
        }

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
            }
        }
    })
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
    fn invalid_workflows_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(queue = "x"),
                quote!(
                    struct W;
                ),
                "expected `name`",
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
