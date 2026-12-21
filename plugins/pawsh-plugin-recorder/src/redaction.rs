//! Secret redaction filter scrubbing credentials, tokens, API keys, and private keys
//! before writing terminal logs or asciinema `.cast` recordings to disk.
//!
//! Built-in coverage:
//! - AWS Access Key IDs (`AKIA...`, `ASIA...`, `AIDA...`) & `aws_secret_access_key`
//! - Bearer tokens & JWTs (`eyJ... . eyJ... . ...`)
//! - GitHub PATs (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`) & GitLab PATs (`glpat-`)
//! - Generic secret assignments (`password=`, `passwd=`, `secret=`, `api_key=`, `access_token=`,
//!   `auth_token=`, `client_secret=`, `private_key=`, both `=` and `:` separators)
//! - OpenAI / Anthropic / Slack API tokens (`sk-...`, `xoxb-...`, etc.)
//! - PEM private key headers & full multi-line PEM private key blocks (stateful streaming!)
//! - User-defined custom regex patterns

use regex::Regex;
use std::sync::OnceLock;

/// Replacement token substituted for redacted secret payloads.
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";
/// Replacement token for PEM private key headers/blocks.
pub const REDACTED_PEM_PLACEHOLDER: &str = "[REDACTED_PEM_PRIVATE_KEY]";

struct BuiltinRule {
    regex: Regex,
    replacement: &'static str,
}

static BUILTIN_RULES: OnceLock<Vec<BuiltinRule>> = OnceLock::new();
static PEM_BEGIN_RE: OnceLock<Regex> = OnceLock::new();
static PEM_END_RE: OnceLock<Regex> = OnceLock::new();

fn builtin_rules() -> &'static [BuiltinRule] {
    BUILTIN_RULES.get_or_init(|| {
        let specs: &[(&str, &str)] = &[
            // 1. Full multi-line PEM private key blocks (in single-buffer redaction)
            (
                r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
                REDACTED_PEM_PLACEHOLDER,
            ),
            // 2. Single-line PEM private key headers / footers
            (
                r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                REDACTED_PEM_PLACEHOLDER,
            ),
            (
                r"-----END [A-Z0-9 ]*PRIVATE KEY-----",
                REDACTED_PEM_PLACEHOLDER,
            ),
            // 3. AWS Access Key IDs
            (
                r"\b(?:AKIA|ASIA|AIDA|AROA|ANPA|ANVA)[0-9A-Z]{16}\b",
                "[REDACTED_AWS_KEY]",
            ),
            // 4. AWS Secret Access Key assignments
            (
                r#"(?i)\b(aws_secret_access_key|aws_session_token)(\s*[:=]\s*)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s;,&|'"`]+)"#,
                "${1}${2}[REDACTED]",
            ),
            // 5. GitHub & GitLab Personal Access Tokens
            (
                r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
                "[REDACTED_GITHUB_TOKEN]",
            ),
            (
                r"\bgh[pousr]_[A-Za-z0-9_]{20,}\b",
                "[REDACTED_GITHUB_TOKEN]",
            ),
            (
                r"\bglpat-[A-Za-z0-9_\-]{20,}\b",
                "[REDACTED_GITLAB_TOKEN]",
            ),
            // 6. Bearer tokens (case-insensitive Authorization / header usage)
            (
                r"(?i)\b(Bearer\s+)[A-Za-z0-9\-._~+/]+=*",
                "${1}[REDACTED_TOKEN]",
            ),
            // 7. Standalone JWTs (header.payload.signature)
            (
                r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
                "[REDACTED_JWT]",
            ),
            // 8. Generic password / secret / api_key / token assignments (preserving key name)
            (
                r#"(?i)\b(password|passwd|pwd|secret|api_key|apikey|access_token|auth_token|refresh_token|client_secret|private_key)(\s*[:=]\s*)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s;,&|'"`]+)"#,
                "${1}${2}[REDACTED]",
            ),
            // 9. OpenAI / Anthropic / Slack API keys
            (
                r"\bsk-(?:proj-|ant-api\d+-)?[A-Za-z0-9\-_]{20,}\b",
                "[REDACTED_API_KEY]",
            ),
            (
                r"\bxox[baprs]-[A-Za-z0-9\-]{10,}\b",
                "[REDACTED_SLACK_TOKEN]",
            ),
        ];

        specs
            .iter()
            .map(|(pat, rep)| BuiltinRule {
                regex: Regex::new(pat).expect("built-in redaction regex must compile"),
                replacement: rep,
            })
            .collect()
    })
}

fn pem_begin_re() -> &'static Regex {
    PEM_BEGIN_RE.get_or_init(|| {
        Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----").expect("PEM begin regex must compile")
    })
}

fn pem_end_re() -> &'static Regex {
    PEM_END_RE.get_or_init(|| {
        Regex::new(r"-----END [A-Z0-9 ]*PRIVATE KEY-----").expect("PEM end regex must compile")
    })
}

/// Stateless secret redactor combining Pawsh's built-in rules with optional user custom regexes.
#[derive(Clone, Debug, Default)]
pub struct SecretRedactor {
    enabled: bool,
    custom_rules: Vec<Regex>,
}

impl SecretRedactor {
    /// Creates a redactor with built-in patterns plus any valid custom regex patterns.
    /// Invalid custom regexes are skipped cleanly (use [`validate_custom_pattern`] for UI feedback).
    pub fn new(enabled: bool, custom_patterns: &[String]) -> Self {
        let mut custom_rules = Vec::new();
        for pat in custom_patterns {
            let trimmed = pat.trim();
            if !trimmed.is_empty()
                && let Ok(re) = Regex::new(trimmed)
            {
                custom_rules.push(re);
            }
        }
        Self {
            enabled,
            custom_rules,
        }
    }

    /// Creates an enabled redactor with built-in patterns only.
    pub fn builtin_only() -> Self {
        Self::new(true, &[])
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[inline]
    pub fn custom_rule_count(&self) -> usize {
        self.custom_rules.len()
    }

    /// Scrubs all matching secrets from `input` and returns the sanitized string.
    pub fn redact(&self, input: &str) -> String {
        if !self.enabled || input.is_empty() {
            return input.to_string();
        }
        let mut current = input.to_string();
        for rule in builtin_rules() {
            if rule.regex.is_match(&current) {
                current = rule
                    .regex
                    .replace_all(&current, rule.replacement)
                    .into_owned();
            }
        }
        for re in &self.custom_rules {
            if re.is_match(&current) {
                current = re.replace_all(&current, REDACTED_PLACEHOLDER).into_owned();
            }
        }
        current
    }

    /// Scrubs UTF-8 text inside raw output bytes (preserving non-matching ANSI sequences intact).
    pub fn redact_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        if !self.enabled || bytes.is_empty() {
            return bytes.to_vec();
        }
        let lossy = String::from_utf8_lossy(bytes);
        self.redact(&lossy).into_bytes()
    }
}

/// Stateful streaming redactor that also scrubs multi-line PEM private key body lines
/// arriving across separate terminal lines or raw I/O chunks.
#[derive(Clone, Debug)]
pub struct StreamingRedactor {
    inner: SecretRedactor,
    in_pem_block: bool,
}

impl StreamingRedactor {
    pub fn new(redactor: SecretRedactor) -> Self {
        Self {
            inner: redactor,
            in_pem_block: false,
        }
    }

    /// Redacts a single completed line while maintaining multi-line PEM private key block state.
    pub fn redact_line(&mut self, line: &str) -> String {
        if !self.inner.is_enabled() {
            return line.to_string();
        }
        let has_begin = pem_begin_re().is_match(line);
        let has_end = pem_end_re().is_match(line);

        if self.in_pem_block {
            if has_end {
                self.in_pem_block = false;
            }
            return REDACTED_PEM_PLACEHOLDER.to_string();
        }
        if has_begin {
            if !has_end {
                self.in_pem_block = true;
            }
            return self.inner.redact(line);
        }
        self.inner.redact(line)
    }

    /// Redacts an arbitrary raw terminal chunk (for `.cast` recording or raw ANSI logging),
    /// handling multi-line PEM blocks that span chunk boundaries.
    pub fn redact_chunk(&mut self, chunk: &str) -> String {
        if !self.inner.is_enabled() || chunk.is_empty() {
            return chunk.to_string();
        }
        let has_begin = pem_begin_re().is_match(chunk);
        let has_end = pem_end_re().is_match(chunk);

        if self.in_pem_block {
            if let Some(m) = pem_end_re().find(chunk) {
                self.in_pem_block = false;
                let suffix = &chunk[m.end()..];
                let mut out = String::from(REDACTED_PEM_PLACEHOLDER);
                if !suffix.is_empty() {
                    out.push_str(&self.inner.redact(suffix));
                }
                return out;
            }
            return REDACTED_PEM_PLACEHOLDER.to_string();
        }

        if has_begin && !has_end {
            self.in_pem_block = true;
            if let Some(m) = pem_begin_re().find(chunk) {
                let prefix = &chunk[..m.start()];
                let mut out = self.inner.redact(prefix);
                out.push_str(REDACTED_PEM_PLACEHOLDER);
                return out;
            }
        }

        self.inner.redact(chunk)
    }
}

/// Validates a user-supplied custom redaction regex pattern before saving it to config.
pub fn validate_custom_pattern(pattern: &str) -> Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err("pattern cannot be empty".to_string());
    }
    Regex::new(trimmed).map(|_| ()).map_err(|e| e.to_string())
}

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
