use proc_macro::TokenStream;

/// Erzeugt `fn antwort() -> u32 { 42 }`.
#[proc_macro]
pub fn antwort(_: TokenStream) -> TokenStream {
    "pub fn antwort() -> u32 { 42 }".parse().unwrap()
}
