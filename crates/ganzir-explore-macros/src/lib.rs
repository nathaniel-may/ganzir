//! The attribute macro behind `#[ganzir_explore::test]`.
//!
//! Depend on `ganzir-explore`, which re-exports it and documents its settings.
//! The expansion names no crate. It reaches everything through the type that
//! the test wrote for its parameter, so it works under whatever name
//! `Cargo.toml` gives `ganzir-explore`.
#![forbid(unsafe_code)]
#![deny(dead_code)]
#![warn(missing_docs)]

use proc_macro::TokenStream;
use proc_macro2::{Ident, TokenStream as Tokens};
use quote::{quote, quote_spanned};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Error, Expr, FnArg, ItemFn, ReturnType, Token, parenthesized, parse_macro_input};

/// Runs a test's body again under every fault.
///
/// See `ganzir-explore`, which re-exports it, for the settings and an example.
///
/// # Abort
///
/// The process aborts, and the report is lost, if a `Drop` in the application
/// or in the test's body panics while a panic unwinds, as anywhere in Rust. A
/// test built with `panic = "abort"` aborts at its first panic. The process can
/// also abort, or be killed, when memory runs out, because the worlds of a run
/// are kept.
#[proc_macro_attribute]
pub fn test(settings: TokenStream, item: TokenStream) -> TokenStream {
    let settings = parse_macro_input!(settings as Settings);
    let body = parse_macro_input!(item as ItemFn);
    expand(&settings, body)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// The settings of the attribute, each as the method call that makes it.
struct Settings(Vec<Tokens>);

impl Parse for Settings {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let settings = Punctuated::<Setting, Token![,]>::parse_terminated(input)?;
        Ok(Self(settings.into_iter().map(|s| s.0).collect()))
    }
}

struct Setting(Tokens);

impl Parse for Setting {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        match name.to_string().as_str() {
            "faults" | "orders" | "max_runs" | "max_steps" | "start" | "starting_deadline"
            | "stopping_deadline" => {
                input.parse::<Token![=]>()?;
                let value: Expr = input.parse()?;
                Ok(Self(quote!(.#name(#value))))
            }
            "thorough" => Ok(Self(quote!(.#name()))),
            "over_limit" => {
                input.parse::<Token![=]>()?;
                over_limit(input).map(Self)
            }
            "assume" => {
                let list;
                parenthesized!(list in input);
                let calls = Punctuated::<Assumption, Token![,]>::parse_terminated(&list)?;
                let calls = calls.iter().map(|a| &a.0);
                Ok(Self(quote!(#(#calls)*)))
            }
            _ => Err(Error::new(
                name.span(),
                "unknown setting: use `faults`, `orders`, `max_runs`, `over_limit`, `assume(..)`, \
                 `thorough`, `start`, `starting_deadline`, `stopping_deadline` or `max_steps`",
            )),
        }
    }
}

/// The value of `over_limit`: `run_all` or `sample(N, seed = S)`.
fn over_limit(input: ParseStream<'_>) -> syn::Result<Tokens> {
    let value: Ident = input.parse()?;
    if value == "run_all" {
        return Ok(quote_spanned!(value.span()=> .run_all()));
    }
    if value == "sample" {
        let args;
        parenthesized!(args in input);
        let runs: Expr = args.parse()?;
        let missing = |_| {
            Error::new(
                value.span(),
                "a sample needs its seed: `sample(1_000, seed = 7)`",
            )
        };
        args.parse::<Token![,]>().map_err(missing)?;
        let seed: Ident = args.parse().map_err(missing)?;
        if seed != "seed" {
            return Err(missing(Error::new(seed.span(), "")));
        }
        args.parse::<Token![=]>()?;
        let seed: Expr = args.parse()?;
        args.parse::<Option<Token![,]>>()?;
        if !args.is_empty() {
            return Err(args.error("a sample takes only a number of runs and a seed"));
        }
        return Ok(quote_spanned!(value.span()=> .sample(#runs, #seed)));
    }
    Err(Error::new(
        value.span(),
        "use `over_limit = run_all` or `over_limit = sample(N, seed = S)`",
    ))
}

/// One statement of `assume(..)`, as its method call.
struct Assumption(Tokens);

impl Parse for Assumption {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        let method = match name.to_string().as_str() {
            "PowerStaysOn" => "power_stays_on",
            "OutcomesOnTime" => "outcomes_on_time",
            "NeverStopped" => "never_stopped",
            "OneInstance" => "one_instance",
            "TimeDoesNotMatter" => "time_does_not_matter",
            "PowerBackWithin" => return longest(&name, "power_back_within", input),
            "ThawsWithin" => return longest(&name, "thaws_within", input),
            _ => {
                return Err(Error::new(
                    name.span(),
                    "unknown statement: use `PowerStaysOn`, `PowerBackWithin(..)`, \
                     `ThawsWithin(..)`, `OutcomesOnTime`, `NeverStopped`, `OneInstance` or \
                     `TimeDoesNotMatter`",
                ));
            }
        };
        let method = Ident::new(method, name.span());
        Ok(Self(quote!(.#method())))
    }
}

/// A statement with the longest time in parentheses, as a call of `method`.
fn longest(name: &Ident, method: &str, input: ParseStream<'_>) -> syn::Result<Assumption> {
    let value;
    parenthesized!(value in input);
    let longest: Expr = value.parse()?;
    let method = Ident::new(method, name.span());
    Ok(Assumption(quote_spanned!(name.span()=> .#method(#longest))))
}

fn expand(settings: &Settings, mut body: ItemFn) -> syn::Result<Tokens> {
    let signature = &body.sig;
    let one = "an explored test takes one parameter: `fn my_test(trial: Trial)`";
    let mut inputs = signature.inputs.iter();
    let (Some(FnArg::Typed(parameter)), None) = (inputs.next(), inputs.next()) else {
        return Err(Error::new(signature.paren_token.span.join(), one));
    };
    if let ReturnType::Type(_, ty) = &signature.output {
        return Err(Error::new(
            ty.span(),
            "an explored test returns nothing: it fails only by a panic, such as an `assert!`",
        ));
    }
    if let Some(asyncness) = &signature.asyncness {
        return Err(Error::new(asyncness.span(), "an explored test isn't async"));
    }
    let trial = &parameter.ty;
    let name = &signature.ident;
    let calls = &settings.0;
    let attributes = core::mem::take(&mut body.attrs);
    Ok(quote! {
        #[::core::prelude::v1::test]
        #(#attributes)*
        fn #name() {
            #body
            <#trial>::check(::core::stringify!(#name), <#trial>::settings() #(#calls)*, #name);
        }
    })
}
