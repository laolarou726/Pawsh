//! Compile-time Fluent (`.ftl`) catalog macro and key/placeholder verifier for Pawsh.
//!
//! Parses each catalog's `locales/<lang>/<catalog>.ftl` files at compile time using pure-Rust
//! `fluent-syntax`, enforcing that:
//! - Every `.ftl` resource parses with zero syntax errors and zero duplicate message IDs.
//! - Every Rust key variant declared in `define_catalog!` exists in `locales/en/<catalog>.ftl`
//!   with a non-empty message value.
//! - Every parameterized constructor `(fn foo(arg1, arg2))` declares the exact set of `$var`
//!   variables referenced by the English Fluent message pattern.
//! - Every discovered `<lang>/<catalog>.ftl` file is embedded via `include_str!`, so binaries
//!   remain self-contained and editing any `.ftl` file automatically triggers incremental rebuilds.

use fluent_syntax::ast::{self, Entry, Expression, InlineExpression, Pattern, PatternElement};
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Attribute, Ident, LitStr, Token, Visibility, braced, parenthesized};

mod kw {
    syn::custom_keyword!(crate_path);
    syn::custom_keyword!(catalog);
    syn::custom_keyword!(namespace);
    syn::custom_keyword!(locales_dir);
    syn::custom_keyword!(en_ftl);
    syn::custom_keyword!(zh_cn_ftl);
}

struct CatalogHeader {
    namespace: LitStr,
    catalog: Option<LitStr>,
    locales_dir: Option<LitStr>,
    en_ftl: Option<LitStr>,
    zh_cn_ftl: Option<LitStr>,
}

impl Parse for CatalogHeader {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut namespace = None;
        let mut catalog = None;
        let mut locales_dir = None;
        let mut en_ftl = None;
        let mut zh_cn_ftl = None;

        while !input.is_empty() {
            let look = input.lookahead1();
            if look.peek(kw::namespace) {
                let _ = input.parse::<kw::namespace>()?;
                let _ = input.parse::<Token![=]>()?;
                namespace = Some(input.parse::<LitStr>()?);
            } else if look.peek(kw::catalog) {
                let _ = input.parse::<kw::catalog>()?;
                let _ = input.parse::<Token![=]>()?;
                catalog = Some(input.parse::<LitStr>()?);
            } else if look.peek(kw::locales_dir) {
                let _ = input.parse::<kw::locales_dir>()?;
                let _ = input.parse::<Token![=]>()?;
                locales_dir = Some(input.parse::<LitStr>()?);
            } else if look.peek(kw::en_ftl) {
                let _ = input.parse::<kw::en_ftl>()?;
                let _ = input.parse::<Token![=]>()?;
                en_ftl = Some(input.parse::<LitStr>()?);
            } else if look.peek(kw::zh_cn_ftl) {
                let _ = input.parse::<kw::zh_cn_ftl>()?;
                let _ = input.parse::<Token![=]>()?;
                zh_cn_ftl = Some(input.parse::<LitStr>()?);
            } else {
                return Err(look.error());
            }

            if input.peek(Token![,]) {
                let _ = input.parse::<Token![,]>()?;
            }
        }

        let namespace = namespace
            .ok_or_else(|| syn::Error::new(input.span(), "missing `namespace = \"...\"`"))?;
        Ok(Self {
            namespace,
            catalog,
            locales_dir,
            en_ftl,
            zh_cn_ftl,
        })
    }
}

struct VariantCtor {
    fn_name: Ident,
    args: Vec<Ident>,
}

struct CatalogVariant {
    attrs: Vec<Attribute>,
    ident: Ident,
    subkey: LitStr,
    ctor: Option<VariantCtor>,
}

impl Parse for CatalogVariant {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let ident = input.parse::<Ident>()?;
        let _ = input.parse::<Token![=>]>()?;
        let subkey = input.parse::<LitStr>()?;

        let ctor = if input.peek(syn::token::Paren) {
            let ctor_content;
            let _ = parenthesized!(ctor_content in input);
            let _ = ctor_content.parse::<Token![fn]>()?;
            let fn_name = ctor_content.parse::<Ident>()?;
            let args_content;
            let _ = parenthesized!(args_content in ctor_content);
            let parsed_args: Punctuated<Ident, Token![,]> =
                args_content.parse_terminated(Ident::parse, Token![,])?;
            if parsed_args.is_empty() {
                return Err(syn::Error::new(
                    fn_name.span(),
                    "parameterized constructor must declare at least one argument",
                ));
            }
            Some(VariantCtor {
                fn_name,
                args: parsed_args.into_iter().collect(),
            })
        } else {
            None
        };

        Ok(Self {
            attrs,
            ident,
            subkey,
            ctor,
        })
    }
}

struct FluentCatalogInput {
    crate_path: TokenStream2,
    attrs: Vec<Attribute>,
    vis: Visibility,
    enum_name: Ident,
    header: CatalogHeader,
    variants: Vec<CatalogVariant>,
}

impl Parse for FluentCatalogInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let _ = input.parse::<Token![@]>()?;
        let _ = input.parse::<kw::crate_path>()?;
        let path_content;
        let _ = parenthesized!(path_content in input);
        let crate_path: TokenStream2 = path_content.parse()?;

        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse::<Visibility>()?;
        let _ = input.parse::<kw::catalog>()?;
        let enum_name = input.parse::<Ident>()?;

        let header_content;
        let _ = parenthesized!(header_content in input);
        let header: CatalogHeader = header_content.parse()?;

        let body_content;
        let _ = braced!(body_content in input);
        let parsed_variants: Punctuated<CatalogVariant, Token![,]> =
            body_content.parse_terminated(CatalogVariant::parse, Token![,])?;

        Ok(Self {
            crate_path,
            attrs,
            vis,
            enum_name,
            header,
            variants: parsed_variants.into_iter().collect(),
        })
    }
}

struct ParsedMessageInfo {
    has_value: bool,
    variables: BTreeSet<String>,
}

fn collect_inline_vars(expr: &InlineExpression<&str>, out: &mut BTreeSet<String>) {
    match expr {
        InlineExpression::VariableReference { id } => {
            out.insert(id.name.to_string());
        }
        InlineExpression::FunctionReference { arguments, .. }
        | InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => {
            for pos in &arguments.positional {
                collect_inline_vars(pos, out);
            }
            for named in &arguments.named {
                collect_inline_vars(&named.value, out);
            }
        }
        InlineExpression::Placeable { expression } => {
            collect_expr_vars(expression, out);
        }
        InlineExpression::StringLiteral { .. }
        | InlineExpression::NumberLiteral { .. }
        | InlineExpression::MessageReference { .. }
        | InlineExpression::TermReference {
            arguments: None, ..
        } => {}
    }
}

fn collect_expr_vars(expr: &Expression<&str>, out: &mut BTreeSet<String>) {
    match expr {
        Expression::Inline(inline) => collect_inline_vars(inline, out),
        Expression::Select { selector, variants } => {
            collect_inline_vars(selector, out);
            for variant in variants {
                collect_pattern_vars(&variant.value, out);
            }
        }
    }
}

fn collect_pattern_vars(pattern: &Pattern<&str>, out: &mut BTreeSet<String>) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expr_vars(expression, out);
        }
    }
}

fn parse_and_index_ftl(
    source_label: &str,
    src: &str,
    span: Span,
) -> syn::Result<BTreeMap<String, ParsedMessageInfo>> {
    let resource = match fluent_syntax::parser::parse(src) {
        Ok(res) => res,
        Err((_partial, errs)) => {
            let details = errs
                .iter()
                .take(4)
                .map(|e| format!("{:?} at {:?}", e.kind, e.pos))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(syn::Error::new(
                span,
                format!("Fluent syntax error in `{source_label}`: {details}"),
            ));
        }
    };

    let mut messages = BTreeMap::new();
    for entry in &resource.body {
        match entry {
            Entry::Message(ast::Message { id, value, .. }) => {
                let mut vars = BTreeSet::new();
                if let Some(pattern) = value {
                    collect_pattern_vars(pattern, &mut vars);
                }
                let info = ParsedMessageInfo {
                    has_value: value.is_some(),
                    variables: vars,
                };
                if messages.insert(id.name.to_string(), info).is_some() {
                    return Err(syn::Error::new(
                        span,
                        format!(
                            "duplicate Fluent message ID `{}` in `{source_label}`",
                            id.name
                        ),
                    ));
                }
            }
            Entry::Junk { content } => {
                return Err(syn::Error::new(
                    span,
                    format!("unparseable Fluent entry in `{source_label}`: `{content}`"),
                ));
            }
            Entry::Term(_)
            | Entry::Comment(_)
            | Entry::GroupComment(_)
            | Entry::ResourceComment(_) => {}
        }
    }
    Ok(messages)
}

enum LoadedSource {
    File {
        lang: String,
        rel_path: String,
        contents: String,
        native_name: Option<String>,
        meta_rel_path: Option<String>,
    },
    Inline {
        lang: String,
        contents: String,
    },
}

impl LoadedSource {
    fn lang(&self) -> &str {
        match self {
            Self::File { lang, .. } | Self::Inline { lang, .. } => lang,
        }
    }

    fn contents(&self) -> &str {
        match self {
            Self::File { contents, .. } | Self::Inline { contents, .. } => contents,
        }
    }

    fn native_name(&self) -> Option<&str> {
        match self {
            Self::File { native_name, .. } => native_name.as_deref(),
            Self::Inline { .. } => None,
        }
    }

    fn meta_include_expr(&self) -> Option<TokenStream2> {
        match self {
            Self::File {
                meta_rel_path: Some(rel),
                ..
            } => {
                let rel_with_slash = format!("/{rel}");
                Some(quote! {
                    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), #rel_with_slash))
                })
            }
            _ => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::File { rel_path, .. } => rel_path.clone(),
            Self::Inline { lang, .. } => format!("<inline {lang}>"),
        }
    }

    fn source_expr(&self) -> TokenStream2 {
        match self {
            Self::File { rel_path, .. } => {
                let rel_with_slash = format!("/{rel_path}");
                quote! {
                    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), #rel_with_slash))
                }
            }
            Self::Inline { contents, .. } => {
                quote! { #contents }
            }
        }
    }
}

fn parse_locale_meta_native_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "native_name" {
            continue;
        }
        let val = raw_val.trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(val)
            .trim();
        if !unquoted.is_empty() {
            return Some(unquoted.to_string());
        }
    }
    None
}

fn discover_locale_files(
    manifest_dir: &Path,
    locales_dir: &str,
    catalog_name: &str,
    span: Span,
) -> syn::Result<Vec<LoadedSource>> {
    let base_dir = manifest_dir.join(locales_dir);
    let read_dir = fs::read_dir(&base_dir).map_err(|err| {
        syn::Error::new(
            span,
            format!(
                "failed to read locales directory `{}`: {err}",
                base_dir.display()
            ),
        )
    })?;

    let mut langs = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|err| {
            syn::Error::new(
                span,
                format!(
                    "failed to iterate locales directory `{}`: {err}",
                    base_dir.display()
                ),
            )
        })?;
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            continue;
        }
        let Some(lang_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if lang_name.starts_with('.') {
            continue;
        }
        let ftl_file = path.join(format!("{catalog_name}.ftl"));
        if let Ok(ftl_meta) = fs::symlink_metadata(&ftl_file)
            && !ftl_meta.file_type().is_symlink()
            && ftl_meta.file_type().is_file()
        {
            langs.push(lang_name.to_string());
        }
    }

    langs.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "en" => 0u8,
            "zh-CN" => 1u8,
            _ => 2u8,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });

    if !langs.iter().any(|l| l == "en") {
        let expected = base_dir.join("en").join(format!("{catalog_name}.ftl"));
        return Err(syn::Error::new(
            span,
            format!(
                "missing required English Fluent catalog file `{}`",
                expected.display()
            ),
        ));
    }

    let mut sources = Vec::with_capacity(langs.len());
    for lang in langs {
        let rel_path = format!("{locales_dir}/{lang}/{catalog_name}.ftl");
        let full_path = manifest_dir.join(&rel_path);
        let contents = fs::read_to_string(&full_path).map_err(|err| {
            syn::Error::new(
                span,
                format!(
                    "failed to read Fluent resource `{}`: {err}",
                    full_path.display()
                ),
            )
        })?;
        let meta_rel = format!("{locales_dir}/{lang}/locale.toml");
        let meta_full = manifest_dir.join(&meta_rel);
        let (native_name, meta_rel_path) = if let Ok(meta_stat) = fs::symlink_metadata(&meta_full)
            && !meta_stat.file_type().is_symlink()
            && meta_stat.file_type().is_file()
        {
            let meta_src = fs::read_to_string(&meta_full).map_err(|err| {
                syn::Error::new(
                    span,
                    format!(
                        "failed to read locale metadata `{}`: {err}",
                        meta_full.display()
                    ),
                )
            })?;
            (parse_locale_meta_native_name(&meta_src), Some(meta_rel))
        } else {
            (None, None)
        };
        sources.push(LoadedSource::File {
            lang,
            rel_path,
            contents,
            native_name,
            meta_rel_path,
        });
    }

    Ok(sources)
}

fn expand_catalog(input: FluentCatalogInput) -> syn::Result<TokenStream2> {
    let FluentCatalogInput {
        crate_path,
        attrs,
        vis,
        enum_name,
        header,
        variants,
    } = input;

    let ns = header.namespace.value();
    if ns.trim().is_empty() || ns.chars().any(char::is_whitespace) {
        return Err(syn::Error::new(
            header.namespace.span(),
            "catalog namespace must be non-empty and contain no whitespace",
        ));
    }

    let (catalog_name, sources) = if let Some(en_lit) = header.en_ftl {
        if header.catalog.is_some() {
            return Err(syn::Error::new(
                en_lit.span(),
                "cannot specify both `catalog = \"...\"` and `en_ftl = \"...\"`",
            ));
        }
        let mut loaded = vec![LoadedSource::Inline {
            lang: "en".to_string(),
            contents: en_lit.value(),
        }];
        if let Some(zh_lit) = header.zh_cn_ftl {
            loaded.push(LoadedSource::Inline {
                lang: "zh-CN".to_string(),
                contents: zh_lit.value(),
            });
        }
        (ns.clone(), loaded)
    } else {
        let cat_lit = header.catalog.ok_or_else(|| {
            syn::Error::new(
                header.namespace.span(),
                "expected `catalog = \"<name>\"` (file-backed .ftl) or `en_ftl = \"...\"` (inline .ftl)",
            )
        })?;
        let cat_name = cat_lit.value();
        let locales_dir = header
            .locales_dir
            .as_ref()
            .map_or_else(|| "locales".to_string(), LitStr::value);
        let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").map_err(|err| {
            syn::Error::new(
                cat_lit.span(),
                format!("CARGO_MANIFEST_DIR is not set during proc-macro expansion: {err}"),
            )
        })?;
        let loaded = discover_locale_files(
            &PathBuf::from(manifest_dir),
            &locales_dir,
            &cat_name,
            cat_lit.span(),
        )?;
        (cat_name, loaded)
    };

    // Parse & syntax-verify every discovered locale `.ftl` resource at compile time.
    let mut en_messages: Option<BTreeMap<String, ParsedMessageInfo>> = None;
    let mut en_label = String::new();
    for source in &sources {
        let label = source.label();
        let parsed = parse_and_index_ftl(&label, source.contents(), header.namespace.span())?;
        if source.lang() == "en" {
            en_messages = Some(parsed);
            en_label = label;
        }
    }

    let en_messages = en_messages.ok_or_else(|| {
        syn::Error::new(
            header.namespace.span(),
            "English (`en`) Fluent resource is required",
        )
    })?;

    // Compile-time key existence, uniqueness, and placeholder parity checks against `en`.
    let mut seen_full_keys = BTreeSet::new();
    let mut full_keys = Vec::with_capacity(variants.len());
    let mut fluent_ids = Vec::with_capacity(variants.len());

    for variant in &variants {
        let subkey = variant.subkey.value();
        if subkey.trim().is_empty() || subkey.chars().any(char::is_whitespace) {
            return Err(syn::Error::new(
                variant.subkey.span(),
                "catalog subkey must be non-empty and contain no whitespace",
            ));
        }
        let full_key = format!("{ns}.{subkey}");
        if !seen_full_keys.insert(full_key.clone()) {
            return Err(syn::Error::new(
                variant.subkey.span(),
                format!("duplicate catalog key `{full_key}` in `{enum_name}`"),
            ));
        }
        let fluent_id = full_key.replace('.', "-");

        let Some(msg_info) = en_messages.get(&fluent_id) else {
            return Err(syn::Error::new(
                variant.ident.span(),
                format!(
                    "missing Fluent message `{fluent_id}` (for key `{full_key}` on `{enum_name}::{}`) in `{en_label}`",
                    variant.ident
                ),
            ));
        };
        if !msg_info.has_value {
            return Err(syn::Error::new(
                variant.ident.span(),
                format!(
                    "Fluent message `{fluent_id}` in `{en_label}` has no value pattern (required for `{enum_name}::{}`)",
                    variant.ident
                ),
            ));
        }

        let declared_args: BTreeSet<String> = variant
            .ctor
            .as_ref()
            .map_or_default(|c| c.args.iter().map(Ident::to_string).collect());

        if msg_info.variables != declared_args {
            let expected_list: Vec<&str> = declared_args.iter().map(String::as_str).collect();
            let actual_list: Vec<&str> = msg_info.variables.iter().map(String::as_str).collect();
            return Err(syn::Error::new(
                variant.ident.span(),
                format!(
                    "Fluent placeholder mismatch for `{fluent_id}` in `{en_label}`: Rust declares {expected_list:?}, but .ftl references {actual_list:?}"
                ),
            ));
        }

        full_keys.push(full_key);
        fluent_ids.push(fluent_id);
    }

    let variant_defs: Vec<TokenStream2> = variants
        .iter()
        .map(|v| {
            let vattrs = &v.attrs;
            let vident = &v.ident;
            quote! {
                #(#vattrs)*
                #vident
            }
        })
        .collect();

    let variant_idents: Vec<&Ident> = variants.iter().map(|v| &v.ident).collect();
    let variant_indices: Vec<usize> = (0..variants.len()).collect();

    let expected_arg_arms: Vec<TokenStream2> = variants
        .iter()
        .map(|v| {
            let vident = &v.ident;
            match &v.ctor {
                None => quote! { Self::#vident => &[] },
                Some(ctor) => {
                    let arg_strs: Vec<String> = ctor.args.iter().map(Ident::to_string).collect();
                    quote! { Self::#vident => &[#(#arg_strs),*] }
                }
            }
        })
        .collect();

    let ctor_fns: Vec<TokenStream2> = variants
        .iter()
        .filter_map(|v| {
            let ctor = v.ctor.as_ref()?;
            let vident = &v.ident;
            let fn_name = &ctor.fn_name;
            let args = &ctor.args;
            let arg_count = args.len();
            let arg_strs: Vec<String> = args.iter().map(Ident::to_string).collect();
            Some(quote! {
                #[inline]
                #[must_use]
                pub fn #fn_name<'a>(
                    #(#args: impl Into<#crate_path::i18n::FormatArg<'a>>),*
                ) -> #crate_path::i18n::FormattedMessage<'a, Self, #arg_count> {
                    #crate_path::i18n::FormattedMessage::new(
                        Self::#vident,
                        [#((#arg_strs, #args.into())),*],
                    )
                }
            })
        })
        .collect();

    let fluent_sources_entries: Vec<TokenStream2> = sources
        .iter()
        .map(|s| {
            let lang = s.lang();
            let expr = s.source_expr();
            quote! { (#lang, #expr) }
        })
        .collect();

    let fluent_locale_meta_entries: Vec<TokenStream2> = sources
        .iter()
        .map(|s| {
            let lang = s.lang();
            let native_expr = if let Some(name) = s.native_name() {
                quote! { Some(#name) }
            } else {
                quote! { None }
            };
            quote! { (#lang, #native_expr) }
        })
        .collect();

    let meta_dep_includes: Vec<TokenStream2> = sources
        .iter()
        .filter_map(LoadedSource::meta_include_expr)
        .collect();

    let en_source_expr = sources
        .iter()
        .find(|s| s.lang() == "en")
        .map(LoadedSource::source_expr)
        .ok_or_else(|| syn::Error::new(header.namespace.span(), "missing `en` Fluent source"))?;

    let zh_source = sources.iter().find(|s| s.lang() == "zh-CN");
    let zh_bundle_expr = match zh_source {
        Some(src) => {
            let expr = src.source_expr();
            quote! {
                #crate_path::i18n::TranslationBundle::from_fluent(
                    #ns,
                    #crate_path::i18n::Locale::ZhCn,
                    #expr,
                    Self::FLUENT_KEYS,
                )
            }
        }
        None => {
            quote! {
                #crate_path::i18n::TranslationBundle::from_fluent(
                    #ns,
                    #crate_path::i18n::Locale::ZhCn,
                    "",
                    Self::FLUENT_KEYS,
                )
            }
        }
    };

    let mut bundle_items = vec![quote! { Self::BUNDLE_EN }];
    if zh_source.is_some() {
        bundle_items.push(quote! { Self::BUNDLE_ZH_CN });
    }
    for extra in sources
        .iter()
        .filter(|s| s.lang() != "en" && s.lang() != "zh-CN")
    {
        let lang = extra.lang();
        let expr = extra.source_expr();
        let native_expr = if let Some(name) = extra.native_name() {
            quote! { Some(#name) }
        } else {
            quote! { None }
        };
        bundle_items.push(quote! {
            #crate_path::i18n::TranslationBundle::from_fluent_tag_with_name(
                #ns,
                #lang,
                #native_expr,
                #expr,
                Self::FLUENT_KEYS,
            )
        });
    }

    let ns_lit = &header.namespace;
    Ok(quote! {
        #(#attrs)*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #vis enum #enum_name {
            #(#variant_defs,)*
        }

        impl #enum_name {
            /// Canonical dot-separated namespace for this catalog.
            pub const NAMESPACE: &'static str = #ns_lit;

            /// Fluent `.ftl` catalog stem name (e.g. `"core"` -> `locales/<lang>/core.ftl`).
            pub const CATALOG_NAME: &'static str = #catalog_name;

            /// Ordered slice of every key variant in this catalog.
            pub const ALL: &'static [Self] = &[
                #(Self::#variant_idents),*
            ];

            /// Static `(full_dot_key, fluent_message_id)` table aligned 1:1 with [`Self::ALL`].
            pub const FLUENT_KEYS: &'static [(&'static str, &'static str)] = &[
                #((#full_keys, #fluent_ids)),*
            ];

            /// Embedded `(bcp47_tag, ftl_source)` resources discovered under `locales/<lang>/`.
            pub const FLUENT_SOURCES: &'static [(&'static str, &'static str)] = &[
                #(#fluent_sources_entries),*
            ];

            /// Optional `(bcp47_tag, native_name)` metadata read from discovered `locale.toml` files.
            pub const FLUENT_LOCALE_META: &'static [(&'static str, ::core::option::Option<&'static str>)] = &[
                #(#fluent_locale_meta_entries),*
            ];

            /// English (`en`) Fluent-backed `TranslationBundle`.
            pub const BUNDLE_EN: #crate_path::i18n::TranslationBundle =
                #crate_path::i18n::TranslationBundle::from_fluent(
                    #ns_lit,
                    #crate_path::i18n::Locale::En,
                    #en_source_expr,
                    Self::FLUENT_KEYS,
                );

            /// Simplified Chinese (`zh-CN`) Fluent-backed `TranslationBundle`.
            pub const BUNDLE_ZH_CN: #crate_path::i18n::TranslationBundle = #zh_bundle_expr;

            /// All discovered static Fluent translation bundles for registry registration.
            pub const BUNDLES: &'static [#crate_path::i18n::TranslationBundle] = &[
                #(#bundle_items),*
            ];

            /// Lazily initialized, process-cached Fluent runtime (`FluentBundle` per bundled locale).
            #[inline]
            pub fn fluent_runtime() -> &'static #crate_path::i18n::FluentCatalogRuntime {
                const _LOCALE_META_DEPS: &[&str] = &[#(#meta_dep_includes),*];
                static RUNTIME: ::std::sync::OnceLock<#crate_path::i18n::FluentCatalogRuntime> =
                    ::std::sync::OnceLock::new();
                RUNTIME.get_or_init(|| {
                    #crate_path::i18n::FluentCatalogRuntime::from_embedded_with_meta(
                        Self::FLUENT_SOURCES,
                        Self::FLUENT_LOCALE_META,
                        Self::FLUENT_KEYS,
                    )
                })
            }

            /// Full qualified key string (`"<namespace>.<subkey>"`) built at compile time.
            #[inline]
            #[must_use]
            pub const fn key(self) -> &'static str {
                match self {
                    #(Self::#variant_idents => #full_keys,)*
                }
            }

            /// Canonical Fluent `.ftl` message identifier (`"<namespace>-<subkey>"`).
            #[inline]
            #[must_use]
            pub const fn fluent_id(self) -> &'static str {
                match self {
                    #(Self::#variant_idents => #fluent_ids,)*
                }
            }

            /// Zero-based variant index aligned with [`Self::ALL`] and [`Self::FLUENT_KEYS`].
            #[inline]
            #[must_use]
            pub const fn variant_index(self) -> usize {
                match self {
                    #(Self::#variant_idents => #variant_indices,)*
                }
            }

            /// Direct Fluent-backed cached lookup for `locale`, falling back along the BCP-47
            /// chain to English (`en`) when a key is missing in the requested locale.
            #[inline]
            #[must_use]
            pub fn resolve(self, locale: #crate_path::i18n::Locale) -> &'static str {
                Self::fluent_runtime().resolve_cached(locale, self.variant_index())
            }

            /// Formats this message via `fluent_bundle::FluentBundle` with named `{$arg}` values
            /// and automatic BCP-47 fallback to `en`.
            #[inline]
            #[must_use]
            pub fn format_args(
                self,
                locale: #crate_path::i18n::Locale,
                args: &[(&str, #crate_path::i18n::FormatArg<'_>)],
            ) -> ::std::string::String {
                Self::fluent_runtime().format_message(locale, self.fluent_id(), args)
            }

            /// Declared placeholder argument names expected by this message's Fluent pattern.
            #[inline]
            #[must_use]
            pub const fn expected_args(self) -> &'static [&'static str] {
                match self {
                    #(#expected_arg_arms,)*
                }
            }

            #(#ctor_fns)*
        }

        impl #crate_path::i18n::MessageKey for #enum_name {
            #[inline]
            fn full_key(self) -> &'static str {
                self.key()
            }

            #[inline]
            fn fluent_id(self) -> &'static str {
                self.fluent_id()
            }

            #[inline]
            fn resolve_static(self, locale: #crate_path::i18n::Locale) -> &'static str {
                self.resolve(locale)
            }

            #[inline]
            fn resolve_static_exact(
                self,
                locale: #crate_path::i18n::Locale,
            ) -> ::core::option::Option<&'static str> {
                Self::fluent_runtime().resolve_exact_cached(locale, self.variant_index())
            }

            #[inline]
            fn format_static_args(
                self,
                locale: #crate_path::i18n::Locale,
                args: &[(&str, #crate_path::i18n::FormatArg<'_>)],
            ) -> ::std::string::String {
                self.format_args(locale, args)
            }

            #[inline]
            fn format_static_exact_args(
                self,
                locale: #crate_path::i18n::Locale,
                args: &[(&str, #crate_path::i18n::FormatArg<'_>)],
            ) -> ::core::option::Option<::std::string::String> {
                Self::fluent_runtime().format_exact_message(locale, self.fluent_id(), args)
            }
        }
    })
}

/// Internal proc-macro invoked by `pawsh_core::define_catalog!` / `pawsh_core::define_fluent_catalog!`.
#[proc_macro]
pub fn __define_fluent_catalog_impl(input: TokenStream) -> TokenStream {
    let parsed = syn::parse_macro_input!(input as FluentCatalogInput);
    match expand_catalog(parsed) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}
