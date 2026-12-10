//! Generates the Swift bindings from the compiled bridge library:
//! `cargo run -p wealthfolio-native-bridge --features bindgen --bin uniffi-bindgen -- generate ...`
fn main() {
    uniffi::uniffi_bindgen_main()
}
