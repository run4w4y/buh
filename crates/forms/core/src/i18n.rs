use std::borrow::Cow;
use std::fmt::Display;

use garde::Validate;
use garde::i18n::{
    I18n, InvalidCreditCard, InvalidEmail, InvalidPhoneNumber, InvalidUrl, IpKind, with_i18n,
};

/// Human-friendly English message formatter for built-in `garde` validation rules.
#[derive(Debug, Clone, Copy, Default)]
pub struct FormI18n;

impl I18n for FormI18n {
    fn length_lower_than(&self, min: usize) -> Cow<'static, str> {
        if min <= 1 {
            Cow::Borrowed("Required")
        } else {
            format!("Must be at least {min} characters").into()
        }
    }

    fn length_greater_than(&self, max: usize) -> Cow<'static, str> {
        format!("Must be at most {max} characters").into()
    }

    fn range_lower_than(&self, min: &dyn Display) -> Cow<'static, str> {
        format!("Must be at least {min}").into()
    }

    fn range_greater_than(&self, max: &dyn Display) -> Cow<'static, str> {
        format!("Must be at most {max}").into()
    }

    fn credit_card_invalid(&self, _reason: InvalidCreditCard) -> Cow<'static, str> {
        Cow::Borrowed("Enter a valid card number")
    }

    fn pattern_no_match(&self, _pattern: &dyn Display) -> Cow<'static, str> {
        Cow::Borrowed("Invalid format")
    }

    fn contains_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        format!("Must contain \"{pattern}\"").into()
    }

    fn url_invalid(&self, _reason: InvalidUrl) -> Cow<'static, str> {
        Cow::Borrowed("Enter a valid URL")
    }

    fn prefix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        format!("Must start with \"{pattern}\"").into()
    }

    fn suffix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        format!("Must end with \"{pattern}\"").into()
    }

    fn phone_number_invalid(&self, _reason: InvalidPhoneNumber) -> Cow<'static, str> {
        Cow::Borrowed("Enter a valid phone number")
    }

    fn ip_invalid(&self, kind: IpKind) -> Cow<'static, str> {
        format!("Enter a valid {kind} address").into()
    }

    fn matches_field_mismatch(&self, field: &dyn Display) -> Cow<'static, str> {
        format!("Must match {field}").into()
    }

    fn email_invalid(&self, _reason: InvalidEmail) -> Cow<'static, str> {
        Cow::Borrowed("Enter a valid email address")
    }

    fn ascii_invalid(&self) -> Cow<'static, str> {
        Cow::Borrowed("Use ASCII characters only")
    }

    fn alphanumeric_invalid(&self) -> Cow<'static, str> {
        Cow::Borrowed("Use letters and digits only")
    }

    fn required_not_set(&self) -> Cow<'static, str> {
        Cow::Borrowed("Required")
    }
}

/// Runs `garde::Validate::validate_with` under [`FormI18n`].
pub fn validate_with_i18n<T: Validate>(value: &T, ctx: &T::Context) -> Result<(), garde::Report> {
    with_i18n(FormI18n, || value.validate_with(ctx))
}

#[cfg(test)]
mod test {
    use garde::Validate;

    use super::validate_with_i18n;
    use crate::FormErrors;

    #[derive(Validate)]
    struct Sample {
        #[garde(length(min = 1, max = 5))]
        name: String,
        #[garde(range(min = 1, max = 65535))]
        port: u16,
        #[garde(url)]
        endpoint: String,
    }

    #[test]
    fn formats_built_in_garde_rules_with_human_friendly_messages() {
        let sample = Sample {
            name: String::new(),
            port: 0,
            endpoint: "not a url".to_owned(),
        };

        let report = validate_with_i18n(&sample, &()).unwrap_err();
        let errors = FormErrors::from(report);

        assert_eq!(errors.first_message("name"), Some("Required"));
        assert_eq!(errors.first_message("port"), Some("Must be at least 1"));
        assert_eq!(errors.first_message("endpoint"), Some("Enter a valid URL"));
    }
}
