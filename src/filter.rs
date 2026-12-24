//! Opt-in include/exclude filters for archive entries (SPEC C17).
//!
//! Patterns match installed relative paths (`/` separators, prefix stripped):
//! `*` and `?` stay within one path segment, `**` spans any number of
//! segments, and `[...]` is a character class. Filters are off by default; when
//! active, non-matching archive entries are skipped, existing local files they
//! would have replaced are preserved, and the plan warns that partial installs
//! can break the program.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Warning attached to every plan using include/exclude filters.
pub const PARTIAL_WARNING: &str =
    "partial install can break the program; skipped files stay untouched";

#[derive(Debug, thiserror::Error)]
pub enum FilterError {
    #[error("filter pattern must not be empty")]
    EmptyPattern,
    #[error("filter pattern '{0}' must be a relative path")]
    AbsolutePattern(String),
    #[error("filter pattern '{0}' must not contain '..' segments")]
    ParentSegment(String),
    #[error("filter pattern '{0}' has an unclosed '[' character class")]
    UnclosedClass(String),
    #[error("filter pattern contains a NUL byte")]
    NulByte,
}

/// User-selected include/exclude glob patterns. Empty lists mean no filtering.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterOptions {
    /// Only entries matching at least one pattern are installed/updated.
    pub include: Vec<String>,
    /// Entries matching any pattern are skipped (exclude wins over include).
    pub exclude: Vec<String>,
}

impl FilterOptions {
    pub fn is_active(&self) -> bool {
        !self.include.is_empty() || !self.exclude.is_empty()
    }

    /// Validate every pattern before any target file is touched.
    pub fn validate(&self) -> Result<(), FilterError> {
        for pattern in self.include.iter().chain(&self.exclude) {
            Glob::parse(pattern)?;
        }
        Ok(())
    }

    pub fn matcher(&self) -> Result<FilterMatcher, FilterError> {
        let include = self
            .include
            .iter()
            .map(|pattern| Glob::parse(pattern))
            .collect::<Result<Vec<_>, _>>()?;
        let exclude = self
            .exclude
            .iter()
            .map(|pattern| Glob::parse(pattern))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(FilterMatcher { include, exclude })
    }

    /// Compact human-readable effective filter for plan displays.
    pub fn describe(&self) -> String {
        let include = if self.include.is_empty() {
            "(all)".to_string()
        } else {
            self.include.join(", ")
        };
        let exclude = if self.exclude.is_empty() {
            "(none)".to_string()
        } else {
            self.exclude.join(", ")
        };
        format!("include: {include}; exclude: {exclude}")
    }
}

#[derive(Debug, Clone, Default)]
pub struct FilterMatcher {
    include: Vec<Glob>,
    exclude: Vec<Glob>,
}

impl FilterMatcher {
    /// Whether an installed relative path passes the filter.
    pub fn allows(&self, rel: &Path) -> bool {
        let path = path_segments(rel);
        let included = self.include.is_empty()
            || self.include.iter().any(|glob| glob.matches_segments(&path));
        if !included {
            return false;
        }
        !self.exclude.iter().any(|glob| glob.matches_segments(&path))
    }
}

fn path_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Glob {
    segments: Vec<String>,
}

impl Glob {
    fn parse(raw: &str) -> Result<Self, FilterError> {
        if raw.trim().is_empty() {
            return Err(FilterError::EmptyPattern);
        }
        if raw.contains('\0') {
            return Err(FilterError::NulByte);
        }
        let normalized = raw.replace('\\', "/");
        if normalized.starts_with('/') {
            return Err(FilterError::AbsolutePattern(raw.to_string()));
        }
        let mut segments = Vec::new();
        for segment in normalized.split('/').filter(|s| !s.is_empty() && *s != ".") {
            if segment == ".." {
                return Err(FilterError::ParentSegment(raw.to_string()));
            }
            validate_class(segment, raw)?;
            segments.push(segment.to_string());
        }
        if segments.is_empty() {
            return Err(FilterError::EmptyPattern);
        }
        Ok(Self { segments })
    }

    fn matches_segments(&self, path: &[String]) -> bool {
        match_segments(&self.segments, path)
    }
}

fn validate_class(segment: &str, raw: &str) -> Result<(), FilterError> {
    let chars: Vec<char> = segment.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut closed = false;
            let mut j = i + 1;
            if j < chars.len() && (chars[j] == '!' || chars[j] == '^') {
                j += 1;
            }
            if j < chars.len() && chars[j] == ']' {
                j += 1;
            }
            while j < chars.len() {
                if chars[j] == ']' {
                    closed = true;
                    break;
                }
                j += 1;
            }
            if !closed {
                return Err(FilterError::UnclosedClass(raw.to_string()));
            }
            i = j;
        }
        i += 1;
    }
    Ok(())
}

fn match_segments(pattern: &[String], path: &[String]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        if match_segments(&pattern[1..], path) {
            return true;
        }
        return !path.is_empty() && match_segments(pattern, &path[1..]);
    }
    if path.is_empty() {
        return false;
    }
    let pat: Vec<char> = pattern[0].chars().collect();
    let seg: Vec<char> = path[0].chars().collect();
    match_segment(&pat, &seg) && match_segments(&pattern[1..], &path[1..])
}

fn match_segment(pattern: &[char], text: &[char]) -> bool {
    let mut memo = vec![vec![None; text.len() + 1]; pattern.len() + 1];
    match_segment_at(pattern, text, 0, 0, &mut memo)
}

fn match_segment_at(
    pattern: &[char],
    text: &[char],
    pi: usize,
    ti: usize,
    memo: &mut [Vec<Option<bool>>],
) -> bool {
    if let Some(cached) = memo[pi][ti] {
        return cached;
    }
    let result = if pi == pattern.len() {
        ti == text.len()
    } else {
        match pattern[pi] {
            '*' => {
                match_segment_at(pattern, text, pi + 1, ti, memo)
                    || (ti < text.len()
                        && match_segment_at(pattern, text, pi, ti + 1, memo))
            }
            '?' => ti < text.len() && match_segment_at(pattern, text, pi + 1, ti + 1, memo),
            '[' => {
                if let Some((matched, next_pi)) = match_class(pattern, pi, text.get(ti).copied())
                {
                    matched && match_segment_at(pattern, text, next_pi, ti + 1, memo)
                } else {
                    ti < text.len()
                        && text[ti] == '['
                        && match_segment_at(pattern, text, pi + 1, ti + 1, memo)
                }
            }
            literal => {
                ti < text.len()
                    && text[ti] == literal
                    && match_segment_at(pattern, text, pi + 1, ti + 1, memo)
            }
        }
    };
    memo[pi][ti] = Some(result);
    result
}

/// Match a `[...]` class starting at `pattern[pi]` against `ch`.
/// Returns `(matched, index after closing ']')`.
fn match_class(pattern: &[char], pi: usize, ch: Option<char>) -> Option<(bool, usize)> {
    let mut j = pi + 1;
    let negate = j < pattern.len() && (pattern[j] == '!' || pattern[j] == '^');
    if negate {
        j += 1;
    }
    let class_start = j;
    if j < pattern.len() && pattern[j] == ']' {
        j += 1;
    }
    while j < pattern.len() && pattern[j] != ']' {
        j += 1;
    }
    if j >= pattern.len() {
        return None;
    }
    let end = j;
    let Some(ch) = ch else {
        return Some((false, end + 1));
    };
    let body = &pattern[class_start..end];
    let mut matched = false;
    let mut k = 0;
    while k < body.len() {
        if k + 2 < body.len() && body[k + 1] == '-' && body[k + 2] != ']' {
            if body[k] <= ch && ch <= body[k + 2] {
                matched = true;
            }
            k += 3;
        } else {
            if body[k] == ch {
                matched = true;
            }
            k += 1;
        }
    }
    if negate {
        matched = !matched;
    }
    Some((matched, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(include: &[&str], exclude: &[&str], path: &str) -> bool {
        let opts = FilterOptions {
            include: include.iter().map(|s| s.to_string()).collect(),
            exclude: exclude.iter().map(|s| s.to_string()).collect(),
        };
        opts.matcher().unwrap().allows(Path::new(path))
    }

    #[test]
    fn default_filter_allows_everything() {
        let opts = FilterOptions::default();
        assert!(!opts.is_active());
        assert!(opts.matcher().unwrap().allows(Path::new("a/b.bin")));
    }

    #[test]
    fn glob_star_question_and_double_star_segments() {
        assert!(allows(&["*.txt"], &[], "readme.txt"));
        assert!(!allows(&["*.txt"], &[], "sub/readme.txt"));
        assert!(allows(&["**/*.txt"], &[], "readme.txt"));
        assert!(allows(&["**/*.txt"], &[], "a/b/readme.txt"));
        assert!(allows(&["data/?.bin"], &[], "data/a.bin"));
        assert!(!allows(&["data/?.bin"], &[], "data/ab.bin"));
        assert!(allows(&["data/**"], &[], "data/x/y.bin"));
        assert!(!allows(&["data/**"], &[], "other/x.bin"));
    }

    #[test]
    fn exclude_wins_over_include_and_classes_work() {
        assert!(!allows(&["**/*.txt"], &["sub/**"], "sub/a.txt"));
        assert!(allows(&["**/*.txt"], &["sub/**"], "a.txt"));
        assert!(allows(&["file[0-9].txt"], &[], "file3.txt"));
        assert!(!allows(&["file[!0-9].txt"], &[], "file3.txt"));
        assert!(allows(&["file[!0-9].txt"], &[], "filex.txt"));
    }

    #[test]
    fn invalid_patterns_are_rejected_before_use() {
        for bad in ["", "/abs", "../up", "foo[bar"] {
            let opts = FilterOptions {
                include: vec![bad.into()],
                exclude: vec![],
            };
            assert!(opts.validate().is_err(), "expected '{bad}' to be rejected");
        }
    }
}
