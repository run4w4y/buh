use dioxus::prelude::ServerFnError;
pub use domain::FieldErrors as FormErrors;

/// Hook for normalizing form values (such as trimming whitespace) prior to validation
/// and submission.
pub trait FormNormalize {
    fn normalize(&mut self) {}
}

/// Extracts structured field errors embedded in a Dioxus [`ServerFnError::ServerError`]
/// `details` payload (`{ "fields": { ... }, "root": [...] }`), if present.
pub fn errors_from_server_fn_error(err: &ServerFnError) -> Option<FormErrors> {
    let ServerFnError::ServerError {
        details: Some(details),
        ..
    } = err
    else {
        return None;
    };

    let parsed: FormErrors = serde_json::from_value(details.clone()).ok()?;

    if parsed.is_empty() {
        return None;
    }

    Some(parsed)
}

#[cfg(test)]
mod test {
    use std::collections::BTreeMap;

    use dioxus::prelude::ServerFnError;

    use super::{FormErrors, errors_from_server_fn_error};

    #[test]
    fn extracts_structured_field_errors_from_server_fn_error() {
        let payload = FormErrors {
            fields: BTreeMap::from([("id".to_owned(), vec!["duplicate node id".to_owned()])]),
            root: Vec::new(),
        };

        let err = ServerFnError::ServerError {
            message: "duplicate node id".to_owned(),
            code: 409,
            details: Some(serde_json::to_value(&payload).unwrap()),
        };

        let extracted = errors_from_server_fn_error(&err).expect("structured errors");
        assert_eq!(extracted.first_message("id"), Some("duplicate node id"));

        let plain = ServerFnError::new("plain error");
        assert!(errors_from_server_fn_error(&plain).is_none());
    }
}
