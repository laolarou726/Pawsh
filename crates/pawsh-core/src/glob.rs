//! Allocation-free wildcard glob matchers (`*` and `?`) shared across Core and plugins.

/// Matches `text` against a `*` / `?` wildcard `pattern` using exact byte equality.
///
/// Runs in `O(N)` worst-case time without backtracking recursion or heap allocation.
#[must_use]
pub fn glob_match_bytes(pat: &[u8], txt: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Case-insensitive `*` / `?` wildcard glob matcher.
///
/// Uses a zero-allocation ASCII byte fast path when both `pattern` and `text` are ASCII,
/// and falls back cleanly to full Unicode lowercase folding for non-ASCII inputs.
#[must_use]
pub fn glob_match_ci(pattern: &str, text: &str) -> bool {
    if pattern.is_ascii() && text.is_ascii() {
        return glob_match_ascii_ci_bytes(pattern.as_bytes(), text.as_bytes());
    }

    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Zero-allocation ASCII case-insensitive byte glob matcher (`*` and `?`).
#[must_use]
fn glob_match_ascii_ci_bytes(pat: &[u8], txt: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi].eq_ignore_ascii_case(&txt[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_match_bytes_handles_wildcards_and_backtracking() {
        assert!(glob_match_bytes(b"prod-*", b"prod-api-01"));
        assert!(!glob_match_bytes(b"prod-*", b"PROD-api-01"));
        assert!(glob_match_bytes(b"a*b*c", b"axxbxxbxxc"));
        assert!(glob_match_bytes(b"host-??", b"host-01"));
        assert!(!glob_match_bytes(b"host-??", b"host-1"));
        assert!(glob_match_bytes(b"***", b""));
    }

    #[test]
    fn glob_match_ci_handles_ascii_and_unicode() {
        assert!(glob_match_ci("PROD-*", "prod-db-01"));
        assert!(glob_match_ci("*staging*", "us-east-STAGING-2"));
        assert!(glob_match_ci("ssh-?", "SSH-a"));
        assert!(!glob_match_ci("prod-*", "dev-01"));
        // Non-ASCII / Unicode path
        assert!(glob_match_ci("生产-*", "生产-集群01"));
        assert!(glob_match_ci("ÜBER-*", "über-host"));
        assert!(!glob_match_ci("生产-?", "生产-集群"));
    }
}
