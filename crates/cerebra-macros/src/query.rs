//! `#[cerebra::query]`.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::{FnArg, ItemFn, ReturnType};

use crate::options;

pub(crate) fn expand(attribute: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
    options::parse(attribute, &[], "query")?;
    let function: ItemFn = syn::parse2(item)?;
    let ident = &function.sig.ident;
    let mut arguments = Vec::new();
    for input in &function.sig.inputs {
        let FnArg::Typed(typed) = input else {
            return Err(syn::Error::new_spanned(
                input,
                "a query is a free function, without `self`",
            ));
        };
        let name = typed.pat.to_token_stream().to_string();
        let ty = typed.ty.to_token_stream().to_string();
        arguments.push(quote!((#name, #ty)));
    }
    let output = match &function.sig.output {
        ReturnType::Default => "()".to_owned(),
        ReturnType::Type(_, output) => output.to_token_stream().to_string(),
    };

    Ok(quote! {
        #function

        ::cerebra::__private::inventory::submit! {
            ::cerebra::registry::QueryInfo {
                name: ::core::stringify!(#ident),
                path: ::core::concat!(::core::module_path!(), "::", ::core::stringify!(#ident)),
                arguments: &[#(#arguments),*],
                output: #output,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn a_query_is_registered_unchanged() {
        let output = expand(
            quote!(),
            quote!(
                pub async fn find(team_id: i64) -> Vec<u8> {
                    todo!()
                }
            ),
        )
        .unwrap()
        .to_string();
        assert!(output.contains("pub async fn find"), "{output}");
        assert!(output.contains("(\"team_id\" , \"i64\")"), "{output}");
        assert!(output.contains("\"Vec < u8 >\""), "{output}");

        let unit = expand(
            quote!(),
            quote!(
                fn ping() {}
            ),
        )
        .unwrap()
        .to_string();
        assert!(unit.contains("output : \"()\""), "{unit}");
    }

    #[test]
    fn invalid_queries_have_actionable_errors() {
        for (attribute, item, expected) in [
            (
                quote!(cached = true),
                quote!(
                    fn q() {}
                ),
                "takes no options",
            ),
            (
                quote!(),
                quote!(
                    struct Q;
                ),
                "expected `fn`",
            ),
            (
                quote!(),
                quote!(
                    fn q(&self) {}
                ),
                "without `self`",
            ),
        ] {
            let error = expand(attribute, item).unwrap_err().to_string();
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }
}
