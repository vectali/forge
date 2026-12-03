use std::collections::BTreeSet;

use crate::Name;

/// Ruby keywords and methods used by generated records and clients.
const RESERVED: &[&str] = &[
    "alias",
    "and",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "defined",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "false",
    "for",
    "if",
    "in",
    "module",
    "next",
    "nil",
    "not",
    "or",
    "redo",
    "rescue",
    "retry",
    "return",
    "self",
    "super",
    "then",
    "true",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
    "allocate",
    "clone",
    "define_singleton_method",
    "display",
    "dup",
    "enum_for",
    "eql",
    "equal",
    "extend",
    "freeze",
    "frozen",
    "hash",
    "initialize",
    "inspect",
    "instance_eval",
    "instance_exec",
    "instance_of",
    "instance_variable_defined",
    "instance_variable_get",
    "instance_variable_set",
    "instance_variables",
    "is_a",
    "it",
    "kind_of",
    "method",
    "methods",
    "object_id",
    "private_methods",
    "protected_methods",
    "public_method",
    "public_methods",
    "public_send",
    "remove_instance_variable",
    "respond_to",
    "send",
    "singleton_class",
    "singleton_method",
    "singleton_methods",
    "tap",
    "to_enum",
    "to_h",
    "to_s",
];

pub(super) fn snake(name: &Name) -> String {
    let name = name.snake();
    if name.is_empty() {
        String::from("value")
    } else if name.starts_with(|ch: char| !ch.is_ascii_lowercase()) {
        format!("field_{name}")
    } else if RESERVED.contains(&name.as_str()) {
        format!("{name}_")
    } else {
        name
    }
}

pub(super) fn constant(name: &Name) -> String {
    let name = name.pascal();
    if name.is_empty() {
        String::from("Value")
    } else if name.starts_with(|ch: char| !ch.is_ascii_uppercase()) {
        format!("Value{name}")
    } else {
        name
    }
}

pub(super) fn enum_constant(name: &Name) -> String {
    let name = name.snake().to_uppercase();
    if name.is_empty() {
        String::from("VALUE")
    } else if name.starts_with(|ch: char| !ch.is_ascii_uppercase()) {
        format!("VALUE_{name}")
    } else {
        name
    }
}

pub(super) fn take(taken: &mut BTreeSet<String>, base: String, separator: &str) -> String {
    if taken.insert(base.clone()) {
        return base;
    }
    for i in 2.. {
        let name = format!("{base}{separator}{i}");
        if taken.insert(name.clone()) {
            return name;
        }
    }
    unreachable!()
}

/// A file name for a generated constant. The allocator also reserves file names
/// because two Ruby constants can have the same snake_case spelling.
pub(super) fn file(name: &str) -> String {
    Name::new(name).snake()
}
