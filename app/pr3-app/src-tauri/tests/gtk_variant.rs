//! Regression coverage for the GTK 3 GLib backport (RUSTSEC-2024-0429).
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::disallowed_macros)]

use glib::variant::ToVariant;

#[test]
fn variant_strings_can_be_borrowed_in_both_directions() {
    let strings = ["first", "سلام", "", "last"];
    let variant = strings.as_slice().to_variant();
    let iter = || variant.array_iter_str().unwrap();
    assert_eq!(iter().collect::<Vec<_>>(), strings);
    assert_eq!(
        iter().rev().collect::<Vec<_>>(),
        ["last", "", "سلام", "first"]
    );
    assert_eq!(iter().nth(1), Some("سلام"));
    assert_eq!(iter().nth_back(1), Some(""));
    assert_eq!(iter().last(), Some("last"));
}
