use crate::error::ApiError;

/// Returns the canonical (trimmed, lowercase) username.
pub fn username(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim().to_lowercase();
    let valid_length = (2..=32).contains(&name.chars().count());
    let valid_chars = name
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if valid_length && valid_chars {
        Ok(name)
    } else {
        Err(ApiError::Invalid("invalid_username"))
    }
}

/// What an app calls itself and the device it runs on; only shown in the device list.
pub fn device_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if (1..=100).contains(&name.chars().count()) && !name.chars().any(char::is_control) {
        Ok(name.to_owned())
    } else {
        Err(ApiError::Invalid("invalid_device_name"))
    }
}

pub fn password(raw: &str) -> Result<(), ApiError> {
    if (8..=128).contains(&raw.chars().count()) {
        Ok(())
    } else {
        Err(ApiError::Invalid("invalid_password"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_are_canonical_and_checked() {
        assert_eq!(username("  Оля.K ").unwrap(), "оля.k");
        for bad in ["", "a", "has space", "a/b", &"x".repeat(33)] {
            assert!(username(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn password_length_counts_characters() {
        assert!(password("пароль1").is_err());
        assert!(password("пароль12").is_ok());
        assert!(password(&"x".repeat(129)).is_err());
    }
}
