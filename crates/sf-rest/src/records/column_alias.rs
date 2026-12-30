//! The rules of a column alias, for the compiler.

use busbar_sf_types::sobjects::SObjectDescriptor;

/// The words no alias can be. An org at API version 66.0 refuses each but `OFFSET` and `ORDER`.
const RESERVED_WORDS: &[&str] = &[
    "AND", "AS", "ASC", "BY", "COUNT", "CUBE", "DESC", "ELSE", "EXCLUDES", "FALSE", "FIRST", "FOR",
    "FROM", "GROUP", "HAVING", "IN", "INCLUDES", "LAST", "LIKE", "LIMIT", "NOT", "NULL", "NULLS",
    "OFFSET", "OR", "ORDER", "ROLLUP", "SELECT", "TRUE", "UPDATE", "USING", "WHERE", "WITH",
];

/// The start of the names an org gives an aggregate with no alias: `expr0`, `expr1`.
const UNALIASED_PREFIX: &[u8] = b"expr";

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

/// Whether `alias` is a reserved word or a name an org keeps for an aggregate with no alias, in
/// any case.
pub(super) const fn is_reserved(alias: &str) -> bool {
    if is_unaliased_name(alias) {
        return true;
    }
    let mut index = 0;
    while index < RESERVED_WORDS.len() {
        if alias.eq_ignore_ascii_case(RESERVED_WORDS[index]) {
            return true;
        }
        index += 1;
    }
    false
}

/// Whether `alias` is `expr` alone or followed by digits only, in any case.
const fn is_unaliased_name(alias: &str) -> bool {
    let alias = alias.as_bytes();
    if alias.len() < UNALIASED_PREFIX.len() {
        return false;
    }
    let mut index = 0;
    while index < alias.len() {
        let fits = if index < UNALIASED_PREFIX.len() {
            alias[index].eq_ignore_ascii_case(&UNALIASED_PREFIX[index])
        } else {
            alias[index].is_ascii_digit()
        };
        if !fits {
            return false;
        }
        index += 1;
    }
    true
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
