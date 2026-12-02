//! The field schema of `#[derive(cerebra::Payload)]`: what `cerebra:run` prompts for (ADR 0007).
//!
//! Each field is described by its serde name (`rename`, `rename_all`), its type, whether it is
//! sensitive, and whether it may be left out (`Option<..>` or `#[serde(default)]`). A payload
//! whose shape can't be described field by field (an enum, a tuple struct, a `flatten`ed field)
//! has no schema: `cerebra:run` then asks for the whole payload as JSON.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::meta::ParseNestedMeta;
use syn::{Attribute, Data, DeriveInput, Fields, LitStr, Type};

/// The serde options of an item or a field that matter to the schema.
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Serde {
    pub(crate) rename: Option<String>,
    pub(crate) rename_all: Option<String>,
    pub(crate) skip: bool,
    pub(crate) flatten: bool,
    pub(crate) default: bool,
}

/// Read every `#[serde(..)]` attribute, skipping the options the schema doesn't need.
pub(crate) fn serde(attributes: &[Attribute]) -> syn::Result<Serde> {
    let mut found = Serde::default();
    for attribute in attributes.iter().filter(|attribute| attribute.path().is_ident("serde")) {
        attribute.parse_nested_meta(|meta| {
            let key = meta.path.get_ident().map(ToString::to_string).unwrap_or_default();
            match key.as_str() {
                "rename" => found.rename = deserialize_name(&meta)?,
                "rename_all" => found.rename_all = deserialize_name(&meta)?,
                "skip" | "skip_deserializing" => found.skip = true,
                "flatten" => found.flatten = true,
                "default" => {
                    found.default = true;
                    skip_value(&meta)?;
                }
                _ => skip_value(&meta)?,
            }
            Ok(())
        })?;
    }
    Ok(found)
}

/// `rename = ".."`, or the `deserialize` name of `rename(serialize = .., deserialize = ..)`.
fn deserialize_name(meta: &ParseNestedMeta<'_>) -> syn::Result<Option<String>> {
    if meta.input.peek(syn::Token![=]) {
        return Ok(Some(meta.value()?.parse::<LitStr>()?.value()));
    }
    let mut name = None;
    meta.parse_nested_meta(|inner| {
        let value = inner.value()?.parse::<LitStr>()?.value();
        if inner.path.is_ident("deserialize") {
            name = Some(value);
        }
        Ok(())
    })?;
    Ok(name)
}

/// Consume an option's `= value` or `(..)`, whatever it holds.
fn skip_value(meta: &ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        meta.value()?.parse::<syn::Expr>()?;
    } else if meta.input.peek(syn::token::Paren) {
        meta.input.parse::<proc_macro2::Group>()?;
    }
    Ok(())
}

/// The name serde gives `field` under `rename_all = rule`. Field names are `snake_case`.
pub(crate) fn renamed(field: &str, rule: &str) -> syn::Result<String> {
    let pascal = || -> String {
        field
            .split('_')
            .map(|word| {
                let mut letters = word.chars();
                letters
                    .next()
                    .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                    .unwrap_or_default()
            })
            .collect()
    };
    Ok(match rule {
        "lowercase" | "snake_case" => field.to_owned(),
        "UPPERCASE" | "SCREAMING_SNAKE_CASE" => field.to_uppercase(),
        "PascalCase" => pascal(),
        "camelCase" => {
            let pascal = pascal();
            let mut letters = pascal.chars();
            letters
                .next()
                .map(|first| first.to_lowercase().chain(letters).collect())
                .unwrap_or_default()
        }
        "kebab-case" => field.replace('_', "-"),
        "SCREAMING-KEBAB-CASE" => field.to_uppercase().replace('_', "-"),
        other => {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                format!("unknown serde `rename_all` rule `{other}`"),
            ));
        }
    })
}

/// The `__fields` body: `Some(&[FieldInfo { .. }, ..])`, or `None` when the payload's shape
/// can't be described field by field.
pub(crate) fn fields(input: &DeriveInput, sensitive: &[String]) -> syn::Result<TokenStream> {
    let none = quote!(::core::option::Option::None);
    let Data::Struct(data) = &input.data else {
        return Ok(none);
    };
    let container = serde(&input.attrs)?;
    let mut described = Vec::new();
    let mut searches = Vec::new();
    match &data.fields {
        Fields::Named(named) => {
            for field in &named.named {
                let options = serde(&field.attrs)?;
                if options.flatten {
                    return Ok(none);
                }
                if options.skip {
                    continue;
                }
                let ident = field.ident.as_ref().map(ToString::to_string).unwrap_or_default();
                let ident = ident.trim_start_matches("r#").to_owned();
                let name = match (&options.rename, &container.rename_all) {
                    (Some(name), _) => name.clone(),
                    (None, Some(rule)) => renamed(&ident, rule)?,
                    (None, None) => ident.clone(),
                };
                let ty = &field.ty;
                let type_name = ty.to_token_stream().to_string();
                let is_sensitive = sensitive.contains(&ident);
                let optional = options.default || container.default || is_option(ty);
                let marked = model(&field.attrs)?;
                if let Some(model) = &marked
                    && is_sensitive
                {
                    return Err(syn::Error::new_spanned(
                        model,
                        "a sensitive field can't use the model picker: its search term and the matching keys \
                         would be shown; `cerebra:run` asks for it without echo instead",
                    ));
                }
                let model = if let Some(model) = marked {
                    let search = quote::format_ident!("__cerebra_search_{ident}");
                    let model_name = model.to_token_stream().to_string().replace(' ', "");
                    searches.push(quote! {
                        fn #search(
                            term: ::std::string::String,
                        ) -> ::cerebra::BoxFuture<
                            'static,
                            ::laravel::Result<::std::vec::Vec<::cerebra::registry::Found>>,
                        > {
                            ::cerebra::__private::search_model::<#model>(<#model>::query(), &term)
                        }
                    });
                    quote!(::core::option::Option::Some(::cerebra::registry::ModelInfo {
                        name: #model_name,
                        search: #search,
                    }))
                } else {
                    quote!(::core::option::Option::None)
                };
                described.push(quote! {
                    ::cerebra::registry::FieldInfo {
                        name: #name,
                        ty: #type_name,
                        sensitive: #is_sensitive,
                        optional: #optional,
                        model: #model,
                    }
                });
            }
        }
        // A unit struct decodes from `null`, not from an object of fields.
        Fields::Unit | Fields::Unnamed(_) => return Ok(none),
    }
    Ok(quote! {{
        #(#searches)*
        const FIELDS: &[::cerebra::registry::FieldInfo] = &[#(#described),*];
        ::core::option::Option::Some(FIELDS)
    }})
}

/// The model of `#[payload(model = path::Model)]` on a field: the field holds that model's key,
/// which `cerebra:run` picks by searching (ADR 0009 D3).
fn model(attributes: &[Attribute]) -> syn::Result<Option<syn::Path>> {
    Ok(field_options(attributes)?.model)
}

/// A field's `#[payload(..)]` options.
#[derive(Default)]
pub(crate) struct FieldOptions {
    /// `model = User`: the field holds that model's key (ADR 0009 D3).
    pub(crate) model: Option<syn::Path>,
    /// `get = Trait`: the derive implements the trait's `fn <field>(&self) -> &T` (ADR 0010 D4).
    pub(crate) get: Vec<syn::Path>,
    /// `get_mut = Trait`: the derive implements the trait's `fn <field>_mut(&mut self) -> &mut T`.
    pub(crate) get_mut: Vec<syn::Path>,
}

/// Read a field's `#[payload(model = .., get = .., get_mut = ..)]`.
pub(crate) fn field_options(attributes: &[Attribute]) -> syn::Result<FieldOptions> {
    let mut found = FieldOptions::default();
    for attribute in attributes
        .iter()
        .filter(|attribute| attribute.path().is_ident("payload"))
    {
        attribute.parse_nested_meta(|meta| {
            let path = || meta.value()?.parse::<syn::Path>();
            if meta.path.is_ident("model") {
                found.model = Some(path()?);
            } else if meta.path.is_ident("get") {
                found.get.push(path()?);
            } else if meta.path.is_ident("get_mut") {
                found.get_mut.push(path()?);
            } else {
                return Err(meta.error(
                    "unknown `#[payload]` field option: expected `model = Model`, `get = Trait` or `get_mut = Trait`",
                ));
            }
            Ok(())
        })?;
    }
    Ok(found)
}

fn is_option(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|last| last.ident == "Option"))
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    fn schema(item: TokenStream, sensitive: &[&str]) -> String {
        let input: DeriveInput = syn::parse2(item).unwrap();
        let sensitive: Vec<String> = sensitive.iter().map(ToString::to_string).collect();
        fields(&input, &sensitive).unwrap().to_string()
    }

    #[test]
    fn a_model_field_gets_a_search() {
        let output = schema(
            quote!(
                struct Assign {
                    #[payload(model = crate::models::User)]
                    user_id: i64,
                    note: String,
                }
            ),
            &[],
        );
        assert!(output.contains("fn __cerebra_search_user_id (term"), "{output}");
        assert!(
            output.contains(
                "search_model :: < crate :: models :: User > (< crate :: models :: User > :: query () , & term)"
            ),
            "{output}"
        );
        assert!(
            output.contains("model : :: core :: option :: Option :: Some (:: cerebra :: registry :: ModelInfo { name : \"crate::models::User\" , search : __cerebra_search_user_id , })"),
            "{output}"
        );
        assert!(output.contains("const FIELDS"), "{output}");
        let input: DeriveInput = syn::parse2(quote!(
            struct Assign {
                #[payload(user = User)]
                user_id: i64,
            }
        ))
        .unwrap();
        let error = fields(&input, &[]).unwrap_err().to_string();
        assert!(error.contains("expected `model = Model`"), "{error}");
        let input: DeriveInput = syn::parse2(quote!(
            struct Rotate {
                #[payload(model = Credential)]
                token: SensitiveString,
            }
        ))
        .unwrap();
        let error = fields(&input, &["token".to_owned()]).unwrap_err().to_string();
        assert!(
            error.contains("a sensitive field can't use the model picker"),
            "{error}"
        );
    }

    #[test]
    fn fields_are_described_by_their_serde_names() {
        let output = schema(
            quote!(
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct SignUp {
                    email_address: String,
                    #[serde(rename = "token")]
                    api_token: SensitiveString,
                    #[serde(rename(serialize = "x", deserialize = "pinCode"))]
                    pin: Option<u32>,
                    #[serde(default, alias = "n")]
                    note: String,
                    #[serde(default = "zero")]
                    count: u32,
                    #[serde(skip)]
                    cache: String,
                    #[serde(skip_deserializing, with = "module")]
                    computed: String,
                    #[serde(with = "module", bound(deserialize = "T: Clone"))]
                    r#type: u8,
                }
            ),
            &["api_token"],
        );
        assert!(
            output.contains("name : \"emailAddress\" , ty : \"String\" , sensitive : false , optional : false"),
            "{output}"
        );
        assert!(
            output.contains("name : \"token\" , ty : \"SensitiveString\" , sensitive : true"),
            "{output}"
        );
        assert!(
            output.contains("name : \"pinCode\" , ty : \"Option < u32 >\" , sensitive : false , optional : true"),
            "{output}"
        );
        assert!(
            output.contains("name : \"note\" , ty : \"String\" , sensitive : false , optional : true"),
            "{output}"
        );
        assert!(output.contains("name : \"count\""), "{output}");
        assert!(output.contains("name : \"type\""), "{output}");
        assert!(!output.contains("cache") && !output.contains("computed"), "{output}");
    }

    #[test]
    fn shapes_without_fields_have_no_schema() {
        for item in [
            quote!(
                enum Choice {
                    A,
                }
            ),
            quote!(
                struct Pair(String, String);
            ),
            quote!(
                struct Outer {
                    #[serde(flatten)]
                    inner: Inner,
                }
            ),
        ] {
            assert_eq!(schema(item, &[]), ":: core :: option :: Option :: None");
        }
        assert_eq!(
            schema(
                quote!(
                    struct Unit;
                ),
                &[]
            ),
            ":: core :: option :: Option :: None",
            "a unit struct decodes from null, not from an object"
        );
        assert_eq!(
            schema(
                quote!(
                    struct Empty {}
                ),
                &[]
            ),
            "{ const FIELDS : & [:: cerebra :: registry :: FieldInfo] = & [] ; :: core :: option :: Option :: Some (FIELDS) }"
        );
        let defaulted = schema(
            quote!(
                #[serde(default)]
                struct Defaults {
                    name: String,
                }
            ),
            &[],
        );
        assert!(defaulted.contains("optional : true"), "{defaulted}");
    }

    #[test]
    fn every_rename_all_rule() {
        for (rule, expected) in [
            ("lowercase", "api_token"),
            ("snake_case", "api_token"),
            ("UPPERCASE", "API_TOKEN"),
            ("SCREAMING_SNAKE_CASE", "API_TOKEN"),
            ("PascalCase", "ApiToken"),
            ("camelCase", "apiToken"),
            ("kebab-case", "api-token"),
            ("SCREAMING-KEBAB-CASE", "API-TOKEN"),
        ] {
            assert_eq!(renamed("api_token", rule).unwrap(), expected, "{rule}");
        }
        assert_eq!(renamed("", "camelCase").unwrap(), "");
        assert!(
            renamed("a", "Train-Case")
                .unwrap_err()
                .to_string()
                .contains("unknown serde")
        );
        let input: DeriveInput = syn::parse2(quote!(
            #[serde(rename_all = "nope")]
            struct Bad {
                a: u8,
            }
        ))
        .unwrap();
        assert!(fields(&input, &[]).is_err());
    }

    #[test]
    fn malformed_serde_options_are_errors() {
        for item in [
            quote!(
                #[serde(rename = 1)]
                struct Bad;
            ),
            quote!(
                #[serde(rename(deserialize = 1))]
                struct Bad;
            ),
            quote!(
                #[serde(default = )]
                struct Bad;
            ),
        ] {
            let input: DeriveInput = syn::parse2(item).unwrap();
            assert!(serde(&input.attrs).is_err());
        }
    }
}
