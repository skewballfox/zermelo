use std::ops::Range;

use proc_macro2::LineColumn;
use quote::ToTokens;
use serde::{Deserialize, Serialize};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, GenericArgument, PathArguments, ReturnType, Signature, Type};
use zermelo_core::FunctionName;

use crate::{LineCol, Span};

/// The Rust expression that replaces the body of a function in a mutant.
///
/// ```
/// use zermelo_cargo::Replacement;
///
/// assert_eq!(Replacement::new("Ok(())").to_string(), "Ok(())");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Replacement(String);

impl Replacement {
    /// Makes a replacement from an expression.
    ///
    /// ```
    /// let replacement = zermelo_cargo::Replacement::new("None");
    /// assert_eq!(replacement.as_str(), "None");
    /// ```
    pub fn new(expression: impl Into<String>) -> Self {
        Self(expression.into())
    }

    /// Returns the expression.
    ///
    /// ```
    /// assert_eq!(zermelo_cargo::Replacement::new("0").as_str(), "0");
    /// ```
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Replacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One function with a body in a source file.
pub struct SourceFunction {
    pub name: FunctionName,
    /// The lines of the function, from the signature to the closing brace.
    pub span: Span,
    /// The bytes of the body, with its braces.
    pub body: Range<usize>,
    /// The tokens of the body, without comments and layout.
    pub body_tokens: String,
    /// The body can change code that does not run the function: the compiler
    /// can run a `const fn`, and other code can use an `impl` in a body.
    pub affects_other_code: bool,
    /// The trivial bodies to try. Empty if the function gets no mutants.
    pub replacements: Vec<Replacement>,
}

/// Lists the functions in a source file, outer functions first. Returns
/// `None` if the file is not valid Rust, or if byte positions in the parsed
/// file do not agree with `source`.
pub fn parse(source: &str) -> Option<Vec<SourceFunction>> {
    let has_shebang = source.starts_with("#!") && !source.starts_with("#![");
    if source.starts_with('\u{feff}') || has_shebang {
        return None;
    }
    let file = syn::parse_file(source).ok()?;
    let mut collector = Collector::default();
    collector.visit_file(&file);
    Some(collector.functions)
}

#[derive(Default)]
struct Collector {
    functions: Vec<SourceFunction>,
    scope: Vec<String>,
    /// The number of `#[cfg(test)]` items around the current item.
    test_depth: usize,
    /// The number of items visited so far.
    items: usize,
}

impl Collector {
    fn within(&mut self, scope: String, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
        let is_test = usize::from(attrs.iter().any(is_test_attribute));
        self.scope.push(scope);
        self.test_depth += is_test;
        visit(self);
        self.test_depth -= is_test;
        self.scope.pop();
    }

    fn function(
        &mut self,
        attrs: &[Attribute],
        sig: &Signature,
        block: &Block,
        visit: impl FnOnce(&mut Self),
    ) {
        self.within(sig.ident.to_string(), attrs, |this| {
            let body_tokens = block.to_token_stream().to_string();
            let mutable = this.test_depth == 0
                && sig.constness.is_none()
                && !matches!(sig.safety, syn::Safety::Unsafe(_));
            let replacements = if mutable {
                replacements(&sig.output, &body_tokens)
            } else {
                Vec::new()
            };
            this.functions.push(SourceFunction {
                name: FunctionName::new(this.scope.join("::")),
                span: Span {
                    start: line_col(sig.span().start()),
                    end: line_col(block.brace_token.span.close().end()),
                },
                body: block.brace_token.span.join().byte_range(),
                body_tokens,
                affects_other_code: sig.constness.is_some(),
                replacements,
            });
            let (index, items) = (this.functions.len() - 1, this.items);
            visit(this);
            this.functions[index].affects_other_code |= this.items > items;
        });
    }
}

impl<'ast> Visit<'ast> for Collector {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.items += 1;
        visit::visit_item(self, item);
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.within(item.ident.to_string(), &item.attrs, |this| {
            visit::visit_item_mod(this, item);
        });
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let ty = compact(&item.self_ty);
        let scope = match &item.trait_ {
            Some((path, _)) => format!("<{ty} as {}>", compact(path)),
            None => ty,
        };
        self.within(scope, &item.attrs, |this| {
            visit::visit_item_impl(this, item);
        });
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.within(item.ident.to_string(), &item.attrs, |this| {
            visit::visit_item_trait(this, item);
        });
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.function(&item.attrs, &item.sig, &item.block, |this| {
            visit::visit_item_fn(this, item);
        });
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(&item.attrs, &item.sig, &item.block, |this| {
            visit::visit_impl_item_fn(this, item);
        });
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(block) = &item.default {
            self.function(&item.attrs, &item.sig, block, |this| {
                visit::visit_trait_item_fn(this, item);
            });
        }
    }
}

/// The columns of coverage regions start at 1, those of `proc_macro2` at 0.
fn line_col(position: LineColumn) -> LineCol {
    let narrow = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    LineCol {
        line: narrow(position.line),
        col: narrow(position.column + 1),
    }
}

/// Returns the tokens of a type or a path without spaces, except between two
/// words.
fn compact(node: &impl ToTokens) -> String {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let tokens = node.to_token_stream().to_string();
    let mut text = String::with_capacity(tokens.len());
    let mut chars = tokens.chars().peekable();
    while let Some(c) = chars.next() {
        let keep = c != ' '
            || (text.ends_with(is_word) && chars.peek().is_some_and(|&next| is_word(next)));
        if keep {
            text.push(c);
        }
    }
    text
}

/// Recognizes `#[test]`, `#[tokio::test]` and `#[cfg(test)]`.
fn is_test_attribute(attribute: &Attribute) -> bool {
    let path = attribute.path();
    if path.is_ident("cfg") {
        return attribute
            .parse_args::<syn::Path>()
            .is_ok_and(|condition| condition.is_ident("test"));
    }
    path.segments
        .last()
        .is_some_and(|segment| segment.ident == "test")
}

/// Returns the trivial bodies for a return type. The list is empty if the
/// type has no trivial value that zermelo knows, or if the body is already
/// trivial.
fn replacements(output: &ReturnType, body_tokens: &str) -> Vec<Replacement> {
    let values = match output {
        ReturnType::Default => vec!["()".to_owned()],
        ReturnType::Type(_, ty) => trivial_values(ty),
    };
    let body = body_tokens
        .strip_prefix('{')
        .and_then(|body| body.strip_suffix('}'))
        .unwrap_or(body_tokens)
        .replace(' ', "");
    let is_trivial = values.iter().any(|value| {
        let value = value.replace(' ', "");
        body == value || (value == "()" && body.is_empty())
    }) || (values.iter().any(|value| value == DEFAULT)
        && EMPTY_VALUES.contains(&body.as_str()));
    if is_trivial {
        return Vec::new();
    }
    values.into_iter().map(Replacement).collect()
}

const DEFAULT: &str = "Default::default()";

/// Other ways to write the default value of a common type.
const EMPTY_VALUES: &[&str] = &[
    "Self::default()",
    "String::new()",
    "Vec::new()",
    "vec![]",
    "HashMap::new()",
    "HashSet::new()",
    "BTreeMap::new()",
    "BTreeSet::new()",
    "VecDeque::new()",
];

fn trivial_values(ty: &Type) -> Vec<String> {
    let owned = |values: &[&str]| values.iter().map(|&value| value.to_owned()).collect();
    match ty {
        Type::Paren(inner) => trivial_values(&inner.elem),
        Type::Group(inner) => trivial_values(&inner.elem),
        Type::Tuple(tuple) if tuple.elems.is_empty() => owned(&["()"]),
        Type::Tuple(_) | Type::Array(_) => owned(&[DEFAULT]),
        Type::Reference(reference) => match &*reference.elem {
            Type::Path(path) if path.path.is_ident("str") => owned(&["\"\""]),
            Type::Slice(_) if reference.mutability.is_none() => owned(&["&[]"]),
            _ => Vec::new(),
        },
        Type::Path(path) => {
            let Some(segment) = path.path.segments.last() else {
                return Vec::new();
            };
            let argument = match &segment.arguments {
                PathArguments::AngleBracketed(arguments) => {
                    arguments.args.iter().find_map(|argument| match argument {
                        GenericArgument::Type(ty) => Some(ty),
                        _ => None,
                    })
                }
                _ => None,
            };
            match segment.ident.to_string().as_str() {
                "bool" => owned(&["true", "false"]),
                "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64"
                | "i128" | "isize" => owned(&["0", "1"]),
                "f32" | "f64" => owned(&["0.0", "1.0"]),
                "Option" => std::iter::once("None".to_owned())
                    .chain(wrapped("Some", argument))
                    .collect(),
                // `fmt::Result` has no arguments. `()` is the most common value.
                "Result" if argument.is_none() => owned(&["Ok(Default::default())"]),
                "Result" => wrapped("Ok", argument),
                _ => owned(&[DEFAULT]),
            }
        }
        _ => Vec::new(),
    }
}

fn wrapped(constructor: &str, argument: Option<&Type>) -> Vec<String> {
    argument
        .map_or_else(Vec::new, trivial_values)
        .into_iter()
        .map(|value| format!("{constructor}({value})"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replacements_of(function: &str) -> Vec<String> {
        parse(function)
            .unwrap()
            .remove(0)
            .replacements
            .into_iter()
            .map(|replacement| replacement.0)
            .collect()
    }

    #[test]
    fn return_type_selects_the_replacements() {
        for (output, expected) in [
            ("", vec!["()"]),
            ("-> bool", vec!["true", "false"]),
            ("-> Option<u8>", vec!["None", "Some(0)", "Some(1)"]),
            ("-> Result<(), Error>", vec!["Ok(())"]),
            ("-> fmt::Result", vec!["Ok(Default::default())"]),
            ("-> &str", vec!["\"\""]),
            ("-> &[u8]", vec!["&[]"]),
            ("-> Point", vec!["Default::default()"]),
            ("-> &Point", vec![]),
            ("-> impl Iterator<Item = u8>", vec![]),
            ("-> !", vec![]),
        ] {
            let function = format!("fn f() {output} {{ work() }}");
            assert_eq!(replacements_of(&function), expected, "{output}");
        }
    }

    #[test]
    fn trivial_const_unsafe_and_test_functions_get_no_mutants() {
        for function in [
            "fn f() {}",
            "fn f() -> bool { true }",
            "fn f() -> Vec<u8> { Vec::new() }",
            "const fn f() -> u8 { g() }",
            "unsafe fn f() -> u8 { g() }",
            "#[test] fn f() { g() }",
            "#[tokio::test] async fn f() { g() }",
        ] {
            assert_eq!(
                replacements_of(function),
                Vec::<String>::new(),
                "{function}"
            );
        }
    }

    #[test]
    fn names_contain_modules_types_and_traits() {
        let source = "
            mod a { impl B<u8> { fn c() { fn d() {} } } }
            impl fmt::Display for B { fn fmt(&self) {} }
            trait T { fn e() {} fn no_body(); }
            #[cfg(test)] mod tests { fn helper() -> u8 { g() } }
        ";
        let functions = parse(source).unwrap();
        let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "a::B<u8>::c",
                "a::B<u8>::c::d",
                "<B as fmt::Display>::fmt",
                "T::e",
                "tests::helper"
            ]
        );
        assert_eq!(functions.last().unwrap().replacements, Vec::new());
    }

    #[test]
    fn const_functions_and_nested_items_affect_other_code() {
        let source = "
            fn plain() { g(); }
            const fn constant() { g(); }
            fn nested() { { impl T for U {} } }
        ";
        let affecting: Vec<bool> = parse(source)
            .unwrap()
            .iter()
            .map(|function| function.affects_other_code)
            .collect();
        assert_eq!(affecting, [false, true, true]);
    }

    #[test]
    fn body_bytes_are_correct_after_other_characters() {
        let source = "// é\nfn f() -> u8 { 'é' as u8 }\n";
        let function = parse(source).unwrap().remove(0);
        assert_eq!(&source[function.body], "{ 'é' as u8 }");
        assert_eq!(function.span.start, LineCol { line: 2, col: 1 });
    }
}
