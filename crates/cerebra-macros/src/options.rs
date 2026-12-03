//! `key = value` options of an attribute.

use proc_macro2::TokenStream;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Expr, Lit, LitStr, Meta, MetaNameValue, Token};

/// An attribute's options: `key = value` pairs and bare flags such as `queued`.
#[derive(Default, Debug)]
pub(crate) struct Options {
    pub(crate) values: Vec<MetaNameValue>,
    pub(crate) flags: Vec<syn::Path>,
}

impl Options {
    /// The value of `key`, if given.
    pub(crate) fn value(&self, key: &str) -> Option<&MetaNameValue> {
        self.values.iter().find(|option| option.path.is_ident(key))
    }

    /// The flag `key`, if given.
    pub(crate) fn flag(&self, key: &str) -> Option<&syn::Path> {
        self.flags.iter().find(|flag| flag.is_ident(key))
    }
}

/// Parse `key = value, ..` and bare flags, accepting only the `allowed` names (a name ending
/// in `!` is a flag), each at most once.
pub(crate) fn parse(attribute: TokenStream, allowed: &[&str], attribute_name: &str) -> syn::Result<Options> {
    let expected = if allowed.is_empty() {
        format!("`#[cerebra::{attribute_name}]` takes no options: write it as `#[cerebra::{attribute_name}]`")
    } else {
        let names: Vec<String> = allowed
            .iter()
            .map(|name| format!("`{}`", name.trim_end_matches('!')))
            .collect();
        format!(
            "unknown `#[cerebra::{attribute_name}]` option: expected {} (the options are listed in \
             the `cerebra` skill, `references/macros.md`)",
            names.join(" or ")
        )
    };
    let mut seen: Vec<String> = Vec::new();
    let mut options = Options::default();
    for meta in Punctuated::<Meta, Token![,]>::parse_terminated.parse2(attribute)? {
        match meta {
            Meta::NameValue(option) => {
                admit(&option.path, false, allowed, &expected, &mut seen)?;
                options.values.push(option);
            }
            Meta::Path(path) => {
                admit(&path, true, allowed, &expected, &mut seen)?;
                options.flags.push(path);
            }
            Meta::List(list) => return Err(syn::Error::new_spanned(list, expected)),
        }
    }
    Ok(options)
}

/// Accept `path` as a value (or a flag) if `allowed` lists it and it wasn't given before.
fn admit(path: &syn::Path, flag: bool, allowed: &[&str], expected: &str, seen: &mut Vec<String>) -> syn::Result<()> {
    let key = path.get_ident().map(ToString::to_string).unwrap_or_default();
    let wanted = if flag { format!("{key}!") } else { key.clone() };
    if !allowed.contains(&wanted.as_str()) {
        return Err(syn::Error::new_spanned(path, expected));
    }
    if seen.contains(&key) {
        return Err(syn::Error::new_spanned(path, format!("`{key}` is given twice")));
    }
    seen.push(key);
    Ok(())
}

/// `::core::option::Option::Some(value)`, or `None`.
pub(crate) fn option_tokens<T: quote::ToTokens>(value: Option<&T>) -> TokenStream {
    value.map_or_else(
        || quote::quote!(::core::option::Option::None),
        |value| quote::quote!(::core::option::Option::Some(#value)),
    )
}

/// The non-empty string literal of `key = "..."`.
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
        assert!(
            error(quote!(name), &["name"]).contains("expected `name`"),
            "a value, not a flag"
        );
        assert!(
            error(quote!(queued = true), &["queued!"]).contains("expected `queued`"),
            "a flag, not a value"
        );
        assert!(error(quote!(other = 1), &["name", "run_if"]).contains("expected `name` or `run_if`"));
        assert!(error(quote!(x = 1), &[]).contains("takes no options"));
        assert!(error(quote!(x(1)), &["x"]).contains("unknown"));
        assert!(error(quote!(name = "a", name = "b"), &["name"]).contains("given twice"));
        assert!(error(quote!(queued, queued), &["queued!"]).contains("given twice"));
        assert!(error(quote!(a::b = 1), &["name"]).contains("unknown"));
        let options = parse(quote!(queued, name = "a"), &["queued!", "name"], "test").unwrap();
        assert!(options.flag("queued").is_some() && options.flag("other").is_none());
        assert!(options.value("name").is_some() && options.value("other").is_none());
        assert_eq!(parse(quote!(), &[], "test").unwrap().values, []);
    }

    #[test]
    fn optional_values_become_options() {
        assert_eq!(
            option_tokens(Some(&quote!("mail"))).to_string(),
            ":: core :: option :: Option :: Some (\"mail\")"
        );
        assert_eq!(
            option_tokens::<TokenStream>(None).to_string(),
            ":: core :: option :: Option :: None"
        );
    }

    #[test]
    fn strings_must_be_non_empty_literals() {
        let options = parse(quote!(name = "users.register"), &["name"], "test").unwrap();
        assert_eq!(string(&options.values[0]).unwrap().value(), "users.register");
        for bad in [quote!(name = ""), quote!(name = 1), quote!(name = users)] {
            let options = parse(bad, &["name"], "test").unwrap();
            assert!(
                string(&options.values[0])
                    .unwrap_err()
                    .to_string()
                    .contains("non-empty string")
            );
        }
    }
}
