//! The two attributes that the daemon's crates are written with. `methods` lets a crate give methods to a type of a crate
//! below it. `interface` lets one feature call another that it does not depend on.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::visit_mut::{self, VisitMut};
use syn::{
    Attribute, FnArg, Ident, ItemTrait, Lifetime, Pat, ReturnType, Signature, TraitItem, Type,
    TypeReference, Visibility, braced, parse_macro_input, parse_quote,
};

/// `#[methods] impl Daemon { … }` in a crate that does not define `Daemon` makes the trait `DaemonMethods` and implements
/// it. A caller needs that trait in scope, which the `prelude` of each crate brings.
#[proc_macro_attribute]
pub fn methods(_: TokenStream, block: TokenStream) -> TokenStream {
    let Methods { attrs, of, methods } = parse_macro_input!(block);
    let Type::Path(path) = &of else {
        return syn::Error::new_spanned(of, "name one type")
            .to_compile_error()
            .into();
    };
    let name = &path.path.segments.last().expect("a type has a name").ident;
    let name = format_ident!("{name}Methods");
    let declared = methods.iter().map(|method| {
        let attrs = method
            .attrs
            .iter()
            .filter(|attr| of_declaration(attr) || attr.path().is_ident("cfg"));
        let sig = declaration(&method.sig, &of);
        quote!(#(#attrs)* #sig;)
    });
    let written = methods.iter().map(|Method { attrs, sig, body }| {
        let attrs = attrs.iter().filter(|attr| !of_declaration(attr));
        quote!(#(#attrs)* #sig #body)
    });
    quote! {
        #[allow(async_fn_in_trait, private_interfaces, clippy::ptr_arg)]
        pub trait #name { #(#declared)* }
        #[allow(private_interfaces)]
        #(#attrs)*
        impl #name for #of { #(#written)* }
    }
    .into()
}

/// What Rust and clippy read on the trait and not on the implementation.
fn of_declaration(attr: &Attribute) -> bool {
    let of_signature =
        |list: &syn::MetaList| list.tokens.to_string().contains("too_many_arguments");
    attr.path().is_ident("must_use") || attr.meta.require_list().is_ok_and(of_signature)
}

struct Methods {
    attrs: Vec<Attribute>,
    of: Type,
    methods: Vec<Method>,
}

struct Method {
    attrs: Vec<Attribute>,
    sig: Signature,
    body: Tokens,
}

impl Parse for Methods {
    fn parse(input: ParseStream) -> syn::Result<Methods> {
        let attrs = input.call(Attribute::parse_outer)?;
        input.parse::<syn::Token![impl]>()?;
        let of = input.parse()?;
        let inside;
        braced!(inside in input);
        let mut methods = Vec::new();
        while !inside.is_empty() {
            let attrs = inside.call(Attribute::parse_outer)?;
            inside.parse::<Visibility>()?;
            let sig = inside.parse()?;
            let body: proc_macro2::Group = inside.parse()?;
            methods.push(Method {
                attrs,
                sig,
                body: quote!(#body),
            });
        }
        Ok(Methods { attrs, of, methods })
    }
}

/// A trait may only name its parameters, not take them apart. In it `Self` stands for any type, so the type is named.
fn declaration(sig: &Signature, of: &Type) -> Signature {
    let mut sig = sig.clone();
    for (at, input) in sig.inputs.iter_mut().enumerate() {
        match input {
            FnArg::Receiver(receiver) if receiver.reference.is_none() => receiver.mutability = None,
            FnArg::Receiver(_) => {}
            FnArg::Typed(input) => {
                input.attrs.clear();
                let name = match &*input.pat {
                    Pat::Ident(named) => named.ident.clone(),
                    _ => format_ident!("unnamed_{at}"),
                };
                input.pat = parse_quote!(#name);
                Named(of).visit_type_mut(&mut input.ty);
            }
        }
    }
    if let ReturnType::Type(_, answer) = &mut sig.output {
        Named(of).visit_type_mut(answer);
    }
    sig
}

struct Named<'a>(&'a Type);

impl VisitMut for Named<'_> {
    fn visit_type_mut(&mut self, of: &mut Type) {
        if matches!(of, Type::Path(path) if path.path.is_ident("Self")) {
            *of = self.0.clone();
        }
        visit_mut::visit_type_mut(self, of);
    }
}

/// `#[interface(garden)] pub trait GardenInterface { … }` declares what a feature offers to the others, as methods of `Daemon`.
/// It makes
/// - the implementation for `Daemon`, which calls through `crate::interfaces::connected().garden`,
/// - `GardenInterfaceTable`, the table of functions that the program puts there,
/// - `provide_garden!()`, which fills that table with the methods of the same names that the feature has.
#[proc_macro_attribute]
pub fn interface(slot: TokenStream, declared: TokenStream) -> TokenStream {
    let slot: Ident = parse_macro_input!(slot);
    let mut declared: ItemTrait = parse_macro_input!(declared);
    let daemon: Type = parse_quote!(Daemon);
    for item in &mut declared.items {
        if let TraitItem::Fn(method) = item {
            method.sig = declaration(&method.sig, &daemon);
        }
    }
    let declared = declared;
    let (trait_name, vis) = (&declared.ident, &declared.vis);
    let calls = format_ident!("{trait_name}Table");
    let provide = format_ident!("provide_{slot}");
    let (mut fields, mut forwards, mut provided) = (vec![], vec![], vec![]);
    for item in &declared.items {
        let TraitItem::Fn(method) = item else {
            return syn::Error::new_spanned(item, "an interface has only functions")
                .to_compile_error()
                .into();
        };
        let Call {
            field,
            forward,
            provide,
        } = call(&slot, &method.sig);
        fields.push(field);
        forwards.push(forward);
        provided.push(provide);
    }
    quote! {
        #[allow(async_fn_in_trait, clippy::too_many_arguments)]
        #declared
        impl #trait_name for Daemon { #(#forwards)* }
        #vis struct #calls { #(#fields),* }
        #[macro_export]
        macro_rules! #provide {
            () => { $crate::interfaces::#slot::#calls { #(#provided),* } };
        }
    }
    .into()
}

struct Call {
    field: Tokens,
    forward: Tokens,
    provide: Tokens,
}

fn call(slot: &Ident, sig: &Signature) -> Call {
    let name = &sig.ident;
    let waits = sig.asyncness.is_some();
    let shared: Lifetime = parse_quote!('call);
    let mut lifetimes = Lifetimes {
        shared: waits.then(|| shared.clone()),
        ..Lifetimes::default()
    };
    let (mut types, mut args): (Vec<Type>, Vec<Ident>) = Default::default();
    let mut of_self = None;
    for input in &sig.inputs {
        let mut of = match input {
            FnArg::Receiver(receiver) => (*receiver.ty).clone(),
            FnArg::Typed(input) => {
                let Pat::Ident(named) = &*input.pat else {
                    unreachable!("a trait only names its parameters")
                };
                args.push(named.ident.clone());
                (*input.ty).clone()
            }
        };
        Named(&parse_quote!(Daemon)).visit_type_mut(&mut of);
        lifetimes.visit_type_mut(&mut of);
        if let (FnArg::Receiver(_), Type::Reference(reference)) = (input, &of) {
            of_self = reference.lifetime.clone();
        }
        types.push(of);
    }
    let written = sig.generics.lifetimes().map(|param| param.lifetime.clone());
    let made: Vec<Lifetime> = match waits {
        true => lifetimes.made.clone(),
        false => written.chain(lifetimes.made.iter().cloned()).collect(),
    };
    let mut answer: Type = match &sig.output {
        ReturnType::Default => parse_quote!(()),
        ReturnType::Type(_, of) => (**of).clone(),
    };
    let lives = match made.contains(&shared) {
        true => shared.clone(),
        false => parse_quote!('static),
    };
    let of_answer = match &made[..] {
        _ if waits => Some(shared),
        [only] => Some(only.clone()),
        _ => of_self,
    };
    if let Some(lifetime) = of_answer {
        Answered {
            lifetime,
            all: waits,
        }
        .visit_type_mut(&mut answer);
    }
    let calls_method = sig.receiver().is_some();
    let (this, own) = match calls_method {
        true => (Some(quote!(this,)), quote!(this.#name(#(#args),*))),
        false => (None, quote!(<Daemon>::#name(#(#args),*))),
    };
    let passed_self = calls_method.then(|| quote!(self,));
    let (answer, own, wait) = match waits {
        true => (
            quote!(::std::pin::Pin<Box<dyn Future<Output = #answer> + Send + #lives>>),
            quote!(::std::boxed::Box::pin(#own)),
            Some(quote!(.await)),
        ),
        false => (quote!(#answer), own, None),
    };
    Call {
        field: quote!(pub #name: for<#(#made),*> fn(#(#types),*) -> #answer),
        forward: quote!(#sig { (crate::interfaces::connected().#slot.#name)(#passed_self #(#args),*) #wait }),
        provide: quote!(#[allow(clippy::disallowed_methods)] #name: |#this #(#args),*| #own),
    }
}

/// A type of a function pointer has to name the lifetimes that a method may leave out.
#[derive(Default)]
struct Lifetimes {
    /// An answer that is awaited borrows everything it was given, so one lifetime stands for all.
    shared: Option<Lifetime>,
    /// What stands behind a `&mut` cannot be shortened to the shared one.
    behind_mut: bool,
    made: Vec<Lifetime>,
}

impl Lifetimes {
    fn next(&mut self) -> Lifetime {
        let shared = self.shared.clone().filter(|_| !self.behind_mut);
        let next = shared.unwrap_or_else(|| {
            Lifetime::new(&format!("'given{}", self.made.len()), Span::call_site())
        });
        if !self.made.contains(&next) {
            self.made.push(next.clone());
        }
        next
    }
}

impl VisitMut for Lifetimes {
    fn visit_type_reference_mut(&mut self, reference: &mut TypeReference) {
        if reference.lifetime.is_none() {
            reference.lifetime = Some(self.next());
        }
        let outer = self.behind_mut;
        self.behind_mut |= reference.mutability.is_some();
        self.visit_type_mut(&mut reference.elem);
        self.behind_mut = outer;
    }
    fn visit_lifetime_mut(&mut self, lifetime: &mut Lifetime) {
        let share = self.shared.is_some() && lifetime.ident != "static";
        if lifetime.ident == "_" || share {
            *lifetime = self.next();
        }
    }
    fn visit_type_bare_fn_mut(&mut self, _: &mut syn::TypeBareFn) {}
    fn visit_parenthesized_generic_arguments_mut(
        &mut self,
        _: &mut syn::ParenthesizedGenericArguments,
    ) {
    }
}

struct Answered {
    lifetime: Lifetime,
    all: bool,
}

impl VisitMut for Answered {
    fn visit_type_reference_mut(&mut self, reference: &mut TypeReference) {
        reference
            .lifetime
            .get_or_insert_with(|| self.lifetime.clone());
        visit_mut::visit_type_reference_mut(self, reference);
    }
    fn visit_lifetime_mut(&mut self, lifetime: &mut Lifetime) {
        if lifetime.ident == "_" || self.all && lifetime.ident != "static" {
            *lifetime = self.lifetime.clone();
        }
    }
    fn visit_type_bare_fn_mut(&mut self, _: &mut syn::TypeBareFn) {}
    fn visit_parenthesized_generic_arguments_mut(
        &mut self,
        _: &mut syn::ParenthesizedGenericArguments,
    ) {
    }
}
