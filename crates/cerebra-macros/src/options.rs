//! `key = value` options of an attribute.

use proc_macro2::TokenStream;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Expr, Lit, LitStr, Meta, MetaNameValue, Token};

/// Parse `key = value, ..`, accepting only the `allowed` keys, each at most once.
pub(crate) fn parse(attribute: TokenStream, allowed: &[&str], attribute_name: &str) -> syn::Result<Vec<MetaNameValue>> {
    let expected = if allowed.is_empty() {
        format!("`#[cerebra::{attribute_name}]` takes no options")
    } else {
        let names: Vec<String> = allowed.iter().map(|name| format!("`{name}`")).collect();
        format!(
            "unknown `#[cerebra::{attribute_name}]` option: expected {}",
            names.join(" or ")
        )
    };
    let mut seen: Vec<String> = Vec::new();
    let mut options = Vec::new();
    for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(attribute)? {
        let Meta::NameValue(option) = meta else {
            return Err(syn::Error::new_spanned(meta, expected));
        };
        let key = option.path.get_ident().map(ToString::to_string).unwrap_or_default();
        if !allowed.contains(&key.as_str()) {
            return Err(syn::Error::new_spanned(&option.path, expected));
        }
        if seen.contains(&key) {
            return Err(syn::Error::new_spanned(&option.path, format!("`{key}` is given twice")));
        }
        seen.push(key);
        options.push(option);
    }
    Ok(options)
}

/// The non-empty string literal of `key = ".."`.
pub(crate) fn string(option: &MetaNameValue) -> syn::Result<LitStr> {
    match &option.value {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(value) if !value.value().is_empty() => Ok(value.clone()),
            _ => Err(not_a_string(option)),
        },
        _ => Err(not_a_string(option)),
    }
}

fn not_a_string(option: &MetaNameValue) -> syn::Error {
    syn::Error::new_spanned(
        &option.value,
        "expected a non-empty string, such as `name = \"users.register\"`",
    )
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn error(attribute: TokenStream, allowed: &[&str]) -> String {
        parse(attribute, allowed, "test").unwrap_err().to_string()
    }

    #[test]
    fn options_are_checked() {
        assert!(error(quote!(queued), &["name"]).contains("expected `name`"));
        assert!(error(quote!(other = 1), &["name", "run_if"]).contains("expected `name` or `run_if`"));
        assert!(error(quote!(x = 1), &[]).contains("takes no options"));
        assert!(error(quote!(name = "a", name = "b"), &["name"]).contains("given twice"));
        assert!(error(quote!(a::b = 1), &["name"]).contains("unknown"));
        assert_eq!(parse(quote!(), &[], "test").unwrap().len(), 0);
    }

    #[test]
    fn strings_must_be_non_empty_literals() {
        let options = parse(quote!(name = "users.register"), &["name"], "test").unwrap();
        assert_eq!(string(&options[0]).unwrap().value(), "users.register");
        for bad in [quote!(name = ""), quote!(name = 1), quote!(name = users)] {
            let options = parse(bad, &["name"], "test").unwrap();
            assert!(
                string(&options[0])
                    .unwrap_err()
                    .to_string()
                    .contains("non-empty string")
            );
        }
    }
}
