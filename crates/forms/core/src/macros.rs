/// Joins dot-separated field identifiers into a static string matching `garde::Path`.
///
/// ```
/// assert_eq!(forms_core::field_path!(xray.port), "xray.port");
/// ```
#[macro_export]
macro_rules! field_path {
    ($first:ident $( . $rest:ident )*) => {
        concat!(stringify!($first) $(, ".", stringify!($rest) )*)
    };
}

/// Compile-time checked dot-path string for a struct type `T`, guaranteed to match `garde::Path`.
#[macro_export]
macro_rules! path {
    ($ty:ty, $first:ident $( . $rest:ident )*) => {{
        const _: fn(&$ty) = |v| {
            let _ = &v.$first $( . $rest )*;
        };
        $crate::field_path!($first $( . $rest )*)
    }};
}

/// Compile-time checked [`crate::FieldBinding`] binding a `Store` field lens and its `garde` path.
#[macro_export]
macro_rules! field {
    ($form:expr, $first:ident $( . $rest:ident )*) => {{
        let __form = $form;
        __form.assert_field(|__v| {
            let _ = &__v.$first $( . $rest )*;
        });
        let __store: ::dioxus::prelude::Store<_> =
            __form.values().$first() $( . $rest () )* .into();
        __form.bind($crate::field_path!($first $( . $rest )*), __store)
    }};
}
