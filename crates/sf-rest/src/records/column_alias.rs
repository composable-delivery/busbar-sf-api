//! The rules of a column alias, for the compiler.

use busbar_sf_types::sobjects::SObjectDescriptor;

/// The reserved words of SOQL, none of which can be an alias.
const RESERVED_WORDS: &[&str] = &[
    "AND", "ASC", "BY", "COUNT", "DESC", "EXCLUDES", "FIRST", "FOR", "FROM", "GROUP", "HAVING",
    "IN", "INCLUDES", "LAST", "LIKE", "LIMIT", "NOT", "NULL", "NULLS", "OFFSET", "OR", "ORDER",
    "SELECT", "UPDATE", "USING", "WHERE", "WITH",
];

/// Whether `alias` is a name: a letter, then letters, digits and single underscores, the last
/// character no underscore.
pub(super) const fn is_name(alias: &str) -> bool {
    let alias = alias.as_bytes();
    if alias.is_empty() || !alias[0].is_ascii_alphabetic() {
        return false;
    }
    let mut index = 1;
    while index < alias.len() {
        let is_underscore = alias[index] == b'_';
        if !is_underscore && !alias[index].is_ascii_alphanumeric() {
            return false;
        }
        if is_underscore && (index + 1 == alias.len() || alias[index + 1] == b'_') {
            return false;
        }
        index += 1;
    }
    true
}

/// Whether `alias` is a reserved word, in any case.
pub(super) const fn is_reserved(alias: &str) -> bool {
    let mut index = 0;
    while index < RESERVED_WORDS.len() {
        if alias.eq_ignore_ascii_case(RESERVED_WORDS[index]) {
            return true;
        }
        index += 1;
    }
    false
}

/// Whether `alias` is the name of the member that states the type of every record, in any case.
pub(super) const fn is_record_attributes(alias: &str) -> bool {
    alias.eq_ignore_ascii_case("attributes")
}

/// Whether `alias` is the name of a field of `object`, in any case.
pub(super) const fn is_field_of(alias: &str, object: &SObjectDescriptor) -> bool {
    let mut index = 0;
    while index < object.fields.len() {
        if alias.eq_ignore_ascii_case(object.fields[index].api_name) {
            return true;
        }
        index += 1;
    }
    false
}
