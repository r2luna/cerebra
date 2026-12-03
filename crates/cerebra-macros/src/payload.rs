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
    let mut bounds = Vec::new();
    let (keys, includes) = match &input.data {
        Data::Struct(data) => struct_fields(&data.fields, &mut bounds)?,
        Data::Enum(data) => enum_fields(data, &mut bounds)?,
        Data::Union(data) => {
            return Err(syn::Error::new_spanned(data.union_token, "a payload can't be a union"));
        }
    };

    let schema = crate::schema::fields(&input, &keys)?;
    let accessors = accessors(&input)?;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let existing = where_clause.map(|clause| &clause.predicates);
    let declared: Vec<&syn::WherePredicate> = existing.into_iter().flatten().collect();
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

        #accessors

        // The explicit collection contract a payload nesting this one calls (ADR 0009 D5).
        impl #impl_generics ::cerebra::__private::Collect for #ident #type_generics
        where
            #(#declared,)*
            // Higher-ranked, so a payload whose own bounds fail reports them once, at
            // `Payload`, not again here.
            for<'__cerebra> Self: ::cerebra::Payload,
        {
            fn collect_secrets(&self, __cerebra_secrets: &mut ::cerebra::__private::Secrets) {
                __cerebra_secrets.merge(&::cerebra::Payload::__secrets(self));
            }
        }
    })
}

/// A struct's sensitive keys, and the statements that collect each field's secrets.
fn struct_fields(fields: &syn::Fields, bounds: &mut Vec<TokenStream>) -> syn::Result<(Vec<String>, Vec<TokenStream>)> {
    let mut keys = Vec::new();
    let mut includes = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let member = member(field, index);
        if let Some(sensitive) = sensitive(field, bounds)? {
            keys.push(name(field, index));
            includes.push(quote_spanned!(sensitive=> __cerebra_secrets.include(&self.#member);));
        } else {
            includes.push(nested(&quote!(&self.#member)));
        }
    }
    Ok((keys, includes))
}

/// An enum's sensitive keys (`Variant.field`), and a statement per variant that collects its
/// fields' secrets.
fn enum_fields(data: &syn::DataEnum, bounds: &mut Vec<TokenStream>) -> syn::Result<(Vec<String>, Vec<TokenStream>)> {
    let mut keys = Vec::new();
    let mut includes = Vec::new();
    for variant in &data.variants {
        let mut bindings = Vec::new();
        let mut collected = Vec::new();
        for (index, field) in variant.fields.iter().enumerate() {
            let binding = format_ident!("__cerebra_{index}");
            if let Some(sensitive) = sensitive(field, bounds)? {
                keys.push(format!("{}.{}", variant.ident, name(field, index)));
                collected.push(quote_spanned!(sensitive=> __cerebra_secrets.include(#binding);));
            } else {
                collected.push(nested(&quote!(#binding)));
            }
            bindings.push((member(field, index), binding));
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
    Ok((keys, includes))
}

/// Collect the secrets of a field whose type collects its own explicitly: a payload that
/// derives `cerebra::Payload`, or a standard container of one, as the type checker decides it
/// through `cerebra::__private::Collect` (ADR 0009 D5). Any other field collects nothing more,
/// by autoref specialization.
fn nested(value: &TokenStream) -> TokenStream {
    quote! {{
        #[allow(unused_imports)]
        use ::cerebra::__private::{NestedPayload as _, NotNested as _};
        (&::cerebra::__private::Nested(#value)).collect_nested(&mut __cerebra_secrets);
    }}
}

/// An enum's fields belong to its variants: there is no field to return for every value, so
/// `get` and `get_mut` on one are an error (review m3).
fn no_variant_accessors(data: &Data) -> syn::Result<()> {
    let Data::Enum(data) = data else { return Ok(()) };
    for field in data.variants.iter().flat_map(|variant| variant.fields.iter()) {
        let options = crate::schema::field_options(&field.attrs)?;
        if !options.get.is_empty() || !options.get_mut.is_empty() {
            return Err(syn::Error::new_spanned(
                field,
                "`get` and `get_mut` are for struct fields: an enum's fields exist only in their variant",
            ));
        }
    }
    Ok(())
}

/// The accessor traits a struct's fields implement, `#[payload(get = Trait)]` and
/// `#[payload(get_mut = Trait)]`: one `impl Trait` per trait, with `fn <field>(&self) -> &T` and
/// `fn <field>_mut(&mut self) -> &mut T`, so an action written against the trait serves every
/// payload that implements it (ADR 0010 D4).
fn accessors(input: &DeriveInput) -> syn::Result<TokenStream> {
    let ident = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    let mut traits: Vec<(syn::Path, Vec<TokenStream>)> = Vec::new();
    let mut add = |path: &syn::Path, method: TokenStream| {
        let key = quote!(#path).to_string();
        match traits
            .iter_mut()
            .find(|(existing, _)| quote!(#existing).to_string() == key)
        {
            Some((_, methods)) => methods.push(method),
            None => traits.push((path.clone(), vec![method])),
        }
    };
    let fields: Vec<&Field> = match &input.data {
        Data::Struct(data) => data.fields.iter().collect(),
        other => {
            no_variant_accessors(other)?;
            Vec::new()
        }
    };
    for field in fields {
        let options = crate::schema::field_options(&field.attrs)?;
        if options.get.is_empty() && options.get_mut.is_empty() {
            continue;
        }
        let Some(name) = &field.ident else {
            return Err(syn::Error::new_spanned(
                field,
                "`get` and `get_mut` name their method after the field: give the field a name",
            ));
        };
        let ty = &field.ty;
        // A getter is named exactly like its field, raw identifiers included (`fn r#type`); a
        // mutable one adds `_mut` to the bare name, which is never a keyword (review m3).
        let plain = name.to_string();
        let plain = plain.trim_start_matches("r#");
        for path in &options.get {
            let method = name;
            add(
                path,
                quote! {
                    fn #method(&self) -> &#ty {
                        &self.#name
                    }
                },
            );
        }
        for path in &options.get_mut {
            let method = format_ident!("{plain}_mut");
            add(
                path,
                quote! {
                    fn #method(&mut self) -> &mut #ty {
                        &mut self.#name
                    }
                },
            );
        }
    }
    Ok(traits
        .into_iter()
        .map(|(path, methods)| {
            quote! {
                impl #impl_generics #path for #ident #type_generics #where_clause {
                    #(#methods)*
                }
            }
        })
        .collect())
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
    fn every_other_field_is_probed_for_a_nested_payload() {
        let output = expanded(quote!(
            struct Wallet {
                main: Card,
                spare: Option<Card>,
                values: domain::Vec<u32>,
                #[sensitive]
                pin: Card,
            }
        ));
        for field in ["main", "spare", "values"] {
            assert!(
                output.contains(&format!("Nested (& self . {field})) . collect_nested")),
                "{field}: {output}"
            );
        }
        assert!(!output.contains("Nested (& self . pin)"), "{output}");
        assert!(
            !output.contains(". iter ()"),
            "dispatched by type, not by name: {output}"
        );
        assert!(
            output.contains("impl :: cerebra :: __private :: Collect for Wallet where for < '__cerebra > Self : :: cerebra :: Payload"),
            "{output}"
        );
        let output = expanded(quote!(
            enum Charge {
                Card(Card, #[sensitive] Pin),
            }
        ));
        assert!(output.contains("Nested (__cerebra_0)"), "{output}");
        assert!(output.contains("include (__cerebra_1)"), "{output}");
        let output = expanded(quote!(
            struct Wrapper<T: Clone>(T)
            where
                T: Copy;
        ));
        assert!(
            output.contains(
                "impl < T : Clone > :: cerebra :: __private :: Collect for Wrapper < T > where T : Copy , for < '__cerebra > Self"
            ),
            "{output}"
        );
    }

    #[test]
    fn fields_implement_accessor_traits() {
        let output = expanded(quote!(
            struct Checkout<T> {
                #[payload(get = HasCard, get_mut = HasCard)]
                card: SensitiveString,
                #[payload(get_mut = cards::Charged)]
                r#ref: Option<T>,
            }
        ));
        assert!(
            output.contains("impl < T > HasCard for Checkout < T > { fn card (& self) -> & SensitiveString { & self . card } fn card_mut (& mut self) -> & mut SensitiveString { & mut self . card } }"),
            "{output}"
        );
        assert!(
            output.contains("impl < T > cards :: Charged for Checkout < T > { fn ref_mut (& mut self) -> & mut Option < T > { & mut self . r#ref } }"),
            "{output}"
        );
        let output = expanded(quote!(
            struct Typed {
                #[payload(get = HasKind, get_mut = HasKind)]
                r#type: String,
            }
        ));
        assert!(
            output.contains(
                "fn r#type (& self) -> & String { & self . r#type } fn type_mut (& mut self) -> & mut String"
            ),
            "{output}"
        );
        let error = expand(quote!(
            enum Choice {
                Card(#[payload(get = HasCard)] SensitiveString),
            }
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("are for struct fields"), "{error}");
        let error = expand(quote!(
            enum Choice {
                Card(#[payload(other = HasCard)] SensitiveString),
            }
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("`get = Trait`"), "{error}");
        let error = expand(quote!(
            struct Pair(#[payload(get = HasCard)] SensitiveString);
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("give the field a name"), "{error}");
        let error = expand(quote!(
            struct Odd {
                #[payload(other = HasCard)]
                card: String,
            }
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("`get = Trait`"), "{error}");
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
            output.contains("if let Self :: Password { email : __cerebra_0 , password : __cerebra_1 , .. } = self"),
            "{output}"
        );
        assert!(
            output.contains("if let Self :: Token { 0 : __cerebra_0 , 1 : __cerebra_1 , .. } = self"),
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
