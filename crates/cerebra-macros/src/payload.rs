//! `#[derive(cerebra::Payload)]`.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Field, GenericArgument, Index, Member, Meta, PathArguments, Type};

pub(crate) fn expand(item: TokenStream) -> syn::Result<TokenStream> {
    let input: DeriveInput = syn::parse2(item)?;
    let ident = &input.ident;
    let validates = !no_validate(&input.attrs)?;

    // Every field is checked, in structs and in every enum variant: a marked field must have a
    // redacting type (ADR 0002 D2). Each sensitive field is also collected explicitly, so a
    // `#[serde(skip_serializing)]` on it can't hide its value from message redaction.
    let mut keys = Vec::new();
    let mut bounds = Vec::new();
    let mut includes = Vec::new();
    match &input.data {
        Data::Struct(data) => {
            for (index, field) in data.fields.iter().enumerate() {
                if let Some(sensitive) = sensitive(field, &mut bounds)? {
                    keys.push(name(field, index));
                    let member = member(field, index);
                    includes.push(quote_spanned!(sensitive=> __cerebra_secrets.include(&self.#member);));
                }
            }
        }
        Data::Enum(data) => {
            for variant in &data.variants {
                let mut bindings = Vec::new();
                let mut collected = Vec::new();
                for (index, field) in variant.fields.iter().enumerate() {
                    let binding = format_ident!("__cerebra_{index}");
                    if let Some(sensitive) = sensitive(field, &mut bounds)? {
                        keys.push(format!("{}.{}", variant.ident, name(field, index)));
                        collected.push(quote_spanned!(sensitive=> __cerebra_secrets.include(#binding);));
                        bindings.push((member(field, index), binding));
                    }
                }
                if collected.is_empty() {
                    continue;
                }
                let variant_ident = &variant.ident;
                let (members, bound): (Vec<_>, Vec<_>) = bindings.into_iter().unzip();
                includes.push(quote! {
                    if let Self::#variant_ident { #(#members: #bound,)* .. } = self {
                        #(#collected)*
                    }
                });
            }
        }
        Data::Union(data) => {
            return Err(syn::Error::new_spanned(data.union_token, "a payload can't be a union"));
        }
    }

    let schema = crate::schema::fields(&input, &keys)?;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let existing = where_clause.map(|clause| &clause.predicates);
    let predicates = existing
        .into_iter()
        .flatten()
        .map(|predicate| quote!(#predicate))
        .chain(bounds);

    // `#[payload(no_validate)]`: no rules, so no `Validate` derive, which is what lets the payload
    // hold a generic `Sensitive<T>` (ADR 0002).
    let validate = validates.then(|| {
        quote! {
            fn validate(
                &self,
            ) -> impl ::core::future::Future<
                Output = ::core::result::Result<(), ::laravel::validation::ValidationError>,
            > + ::core::marker::Send {
                <Self as ::laravel::validation::Validate>::validate(self)
            }
        }
    });

    Ok(quote! {
        impl #impl_generics ::cerebra::Payload for #ident #type_generics where #(#predicates,)* {
            #validate

            fn snapshot(&self) -> ::cerebra::__private::Value {
                ::cerebra::__private::snapshot(self)
            }

            fn sensitive_keys() -> &'static [&'static str] {
                &[#(#keys),*]
            }

            fn __fields() -> ::core::option::Option<&'static [::cerebra::registry::FieldInfo]> {
                #schema
            }

            fn __secrets(&self) -> ::cerebra::__private::Secrets {
                #[allow(unused_mut)]
                let mut __cerebra_secrets = ::cerebra::__private::Secrets::of(self);
                #(#includes)*
                __cerebra_secrets
            }
        }
    })
}

/// Whether the struct has `#[payload(no_validate)]`, the only `#[payload]` option.
fn no_validate(attributes: &[syn::Attribute]) -> syn::Result<bool> {
    let mut found = false;
    for attribute in attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("payload"))
    {
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("no_validate") {
                found = true;
                Ok(())
            } else {
                Err(meta.error("unknown `#[payload]` option: expected `no_validate`"))
            }
        })?;
    }
    Ok(found)
}

/// If the field is sensitive (marked, or of a sensitive type), the span to report it at; a
/// marked field also gets a `Redacted` bound on its type.
fn sensitive(field: &Field, bounds: &mut Vec<TokenStream>) -> syn::Result<Option<Span>> {
    let marked = marked(&field.attrs)?;
    let ty = &field.ty;
    if marked {
        bounds.push(quote_spanned!(ty.span()=> #ty: ::cerebra::Redacted));
    }
    Ok((marked || is_sensitive_type(ty)).then(|| ty.span()))
}

/// A field's key: its name, or its position in a tuple.
fn name(field: &Field, index: usize) -> String {
    field
        .ident
        .as_ref()
        .map_or_else(|| index.to_string(), ToString::to_string)
}

/// A field as `self.#member` or in a pattern: its name, or its index.
fn member(field: &Field, index: usize) -> Member {
    field
        .ident
        .clone()
        .map_or_else(|| Member::Unnamed(Index::from(index)), Member::Named)
}

/// Whether the field has `#[sensitive]`, which takes no arguments.
fn marked(attributes: &[syn::Attribute]) -> syn::Result<bool> {
    let mut found = false;
    for attribute in attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("sensitive"))
    {
        if !matches!(attribute.meta, Meta::Path(_)) {
            return Err(syn::Error::new_spanned(attribute, "`#[sensitive]` takes no arguments"));
        }
        found = true;
    }
    Ok(found)
}

/// `SensitiveString` or `Sensitive<..>`, also inside `Option`, `Vec` or `Box`. Syntactic, so a
/// renamed import isn't seen; mark such a field `#[sensitive]` instead.
fn is_sensitive_type(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    // A parsed type path always has a last segment.
    path.path
        .segments
        .last()
        .is_some_and(|last| match last.ident.to_string().as_str() {
            "SensitiveString" | "Sensitive" => true,
            "Option" | "Vec" | "Box" => match &last.arguments {
                PathArguments::AngleBracketed(arguments) => arguments.args.iter().any(|argument| match argument {
                    GenericArgument::Type(inner) => is_sensitive_type(inner),
                    _ => false,
                }),
                _ => false,
            },
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn expanded(item: TokenStream) -> String {
        expand(item).unwrap().to_string()
    }

    #[test]
    fn the_payload_validates_with_its_rules_and_lists_its_sensitive_keys() {
        let output = expanded(quote!(
            struct Login {
                email: String,
                #[sensitive]
                card: Card,
                password: cerebra::SensitiveString,
                pin: Option<Sensitive<u32>>,
                tags: Vec<String>,
                raw: Box<str>,
                reference: &'static str,
                option: Option,
                callback: Option<fn()>,
                borrowed: Vec<'static>,
            }
        ));
        assert!(output.contains("impl :: cerebra :: Payload for Login"), "{output}");
        assert!(output.contains("Validate > :: validate (self)"), "{output}");
        assert!(output.contains("& [\"card\" , \"password\" , \"pin\"]"), "{output}");
        assert!(output.contains("Card : :: cerebra :: Redacted"), "{output}");
    }

    #[test]
    fn generics_tuples_and_enums_are_supported() {
        let output = expanded(quote!(
            struct Wrapper<T>(#[sensitive] T, String)
            where
                T: Clone;
        ));
        assert!(output.contains("T : Clone , T : :: cerebra :: Redacted"), "{output}");
        assert!(output.contains("& [\"0\"]"), "{output}");
        let output = expanded(quote!(
            enum Choice {
                A,
            }
        ));
        assert!(output.contains("& []"), "{output}");
    }

    #[test]
    fn enum_variants_are_checked_and_collected() {
        let output = expanded(quote!(
            enum Login {
                Password {
                    email: String,
                    #[sensitive]
                    password: Card,
                },
                Token(String, SensitiveString),
                Anonymous,
            }
        ));
        assert!(output.contains("& [\"Password.password\" , \"Token.1\"]"), "{output}");
        assert!(output.contains("Card : :: cerebra :: Redacted"), "{output}");
        assert!(
            output.contains("if let Self :: Password { password : __cerebra_1 , .. } = self"),
            "{output}"
        );
        assert!(
            output.contains("if let Self :: Token { 1 : __cerebra_1 , .. } = self"),
            "{output}"
        );
    }

    #[test]
    fn sensitive_fields_are_collected_explicitly() {
        let output = expanded(quote!(
            struct Login {
                #[serde(skip_serializing)]
                token: SensitiveString,
            }
        ));
        assert!(
            output.contains("__cerebra_secrets . include (& self . token)"),
            "{output}"
        );
    }

    #[test]
    fn no_validate_drops_the_validate_requirement() {
        let output = expanded(quote!(
            #[payload(no_validate)]
            struct Card {
                number: Sensitive<u64>,
            }
        ));
        assert!(!output.contains("Validate"), "{output}");
        assert!(output.contains("& [\"number\"]"), "{output}");
    }

    #[test]
    fn invalid_input_is_rejected() {
        let error = expand(quote!(union U { a: u8 })).unwrap_err();
        assert!(error.to_string().contains("can't be a union"), "{error}");
        let error = expand(quote!(
            #[payload(strict)]
            struct P {}
        ))
        .unwrap_err();
        assert!(error.to_string().contains("expected `no_validate`"), "{error}");
        assert!(
            expand(quote!(
                fn not_a_type() {}
            ))
            .is_err()
        );
        let error = expand(quote!(
            struct P {
                #[sensitive(always)]
                a: String,
            }
        ))
        .unwrap_err();
        assert!(error.to_string().contains("takes no arguments"), "{error}");
    }
}
