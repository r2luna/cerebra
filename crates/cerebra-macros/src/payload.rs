//! `#[derive(cerebra::Payload)]`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::DeriveInput;

pub(crate) fn expand(item: TokenStream) -> syn::Result<TokenStream> {
    let input: DeriveInput = syn::parse2(item)?;
    let ident = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();

    Ok(quote! {
        impl #impl_generics ::cerebra::Payload for #ident #type_generics #where_clause {
            fn validate(
                &self,
            ) -> impl ::core::future::Future<
                Output = ::core::result::Result<(), ::laravel::validation::ValidationError>,
            > + ::core::marker::Send {
                <Self as ::laravel::validation::Validate>::validate(self)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn the_payload_validates_with_its_rules() {
        let output = expand(quote!(
            struct RegisterUser {
                email: String,
            }
        ))
        .unwrap()
        .to_string();
        assert!(
            output.contains("impl :: cerebra :: Payload for RegisterUser"),
            "{output}"
        );
        assert!(output.contains("Validate > :: validate (self)"), "{output}");
        assert!(
            expand(quote!(
                fn not_a_type() {}
            ))
            .is_err()
        );
    }
}
