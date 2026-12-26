//! Secret redaction filter for `pawsh.recorder`, delegating to the shared
//! [`pawsh_core::redaction`] engine so terminal logs, `.cast` recordings, and AI assistant
//! payloads share one consistent, well-tested redaction library.

pub use pawsh_core::redaction::{
    REDACTED_PEM_PLACEHOLDER, REDACTED_PLACEHOLDER, RedactionCategory, RedactionPatternError,
    RedactionResult, SecretRedactor, StreamingRedactor, validate_custom_pattern,
    validate_redaction_pattern,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_aws_jwt_bearer_github_gitlab_assignments_and_pem_headers() {
        let redactor = SecretRedactor::builtin_only();

        let aws = redactor.redact("export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE");
        assert!(!aws.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(aws.contains("[REDACTED_AWS_KEY]"));

        let bearer = redactor.redact(
            "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcDEF123456",
        );
        assert!(!bearer.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(bearer.contains("Bearer [REDACTED_TOKEN]"));

        let standalone_jwt = redactor.redact("token eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U ok");
        assert!(!standalone_jwt.contains("dozjgNryP4J3jVmNHl0w5N"));
        assert!(standalone_jwt.contains("[REDACTED_JWT]"));

        let ghp = redactor.redact("clone https://ghp_1234567890abcdefghij1234567890@github.com");
        assert!(!ghp.contains("ghp_1234567890"));
        assert!(ghp.contains("[REDACTED_GITHUB_TOKEN]"));

        let glpat = redactor.redact("TOKEN=glpat-abcdefghijklmnopqrstuvwx");
        assert!(!glpat.contains("glpat-abcd"));
        assert!(glpat.contains("[REDACTED_GITLAB_TOKEN]"));

        let assign = redactor.redact(
            "mysql -u root password=SuperSecret123! api_key: \"my-key-99\" secret='topsecret'",
        );
        assert!(!assign.contains("SuperSecret123"));
        assert!(!assign.contains("my-key-99"));
        assert!(!assign.contains("topsecret"));
        assert!(assign.contains("password=[REDACTED]"));
        assert!(assign.contains("api_key: [REDACTED]"));
        assert!(assign.contains("secret=[REDACTED]"));

        let pem = redactor.redact(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n-----END OPENSSH PRIVATE KEY-----",
        );
        assert!(!pem.contains("b3BlbnNzaC1rZXktdjE"));
        assert_eq!(pem, REDACTED_PEM_PLACEHOLDER);
    }

    #[test]
    fn streaming_redactor_scrubs_multiline_pem_body_lines_and_custom_regex() {
        let redactor = SecretRedactor::new(true, &[r"INTERNAL_TOKEN_[A-Z0-9]{8}".to_string()]);
        let mut stream = StreamingRedactor::new(redactor);

        assert_eq!(
            stream.redact_line("-----BEGIN RSA PRIVATE KEY-----"),
            REDACTED_PEM_PLACEHOLDER
        );
        assert_eq!(
            stream.redact_line("MIIEpAIBAAKCAQEA7V1nSecretKeyMaterialLine1"),
            REDACTED_PEM_PLACEHOLDER
        );
        assert_eq!(
            stream.redact_line("-----END RSA PRIVATE KEY-----"),
            REDACTED_PEM_PLACEHOLDER
        );
        // After END, normal text resumes while custom regex still redacts.
        let after = stream.redact_line("connected with INTERNAL_TOKEN_ABCD1234 ok");
        assert_eq!(after, "connected with [REDACTED] ok");
    }

    #[test]
    fn disabled_redactor_passes_text_through_unchanged() {
        let redactor = SecretRedactor::new(false, &[]);
        let raw = "password=plain AKIAIOSFODNN7EXAMPLE";
        assert_eq!(redactor.redact(raw), raw);
    }
}
