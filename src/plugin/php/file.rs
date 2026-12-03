use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt::{self, Write};

use crate::{Err, File};

/// A file in the generated Composer package.
pub struct PackageFile {
    pub(super) path: String,
    pub(super) source: String,
}

impl File for PackageFile {
    fn path(&self) -> &str {
        &self.path
    }

    fn content(&self) -> Result<Cow<'_, [u8]>, Err> {
        Ok(Cow::Borrowed(self.source.as_bytes()))
    }
}

/// A class relative to the package's root namespace.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Class {
    pub module: &'static str,
    pub name: String,
}

impl Class {
    pub fn new(module: &'static str, name: impl Into<String>) -> Self {
        Self {
            module,
            name: name.into(),
        }
    }
}

pub(super) struct Source<'a> {
    namespace: &'a str,
    class: Class,
    imports: BTreeSet<Class>,
    body: String,
    indent: usize,
}

impl<'a> Source<'a> {
    pub fn new(namespace: &'a str, class: Class) -> Self {
        Self {
            namespace,
            class,
            imports: BTreeSet::new(),
            body: String::new(),
            indent: 0,
        }
    }

    pub fn ident(&mut self, class: &Class) -> String {
        if class.module != self.class.module {
            self.imports.insert(class.clone());
        }
        class.name.clone()
    }

    pub fn line(&mut self, line: impl fmt::Display) {
        let start = self.body.len();
        write!(self.body, "{line}").unwrap();
        if self.body.len() != start && self.indent != 0 {
            self.body.insert_str(start, &"    ".repeat(self.indent));
        }
        self.body.push('\n');
    }

    pub fn blank(&mut self) {
        self.line("");
    }

    pub fn indent(&mut self, emit: impl FnOnce(&mut Self)) {
        self.indent += 1;
        emit(self);
        self.indent -= 1;
    }

    pub fn block(&mut self, declaration: impl fmt::Display, emit: impl FnOnce(&mut Self)) {
        self.line(declaration);
        self.line("{");
        self.indent(emit);
        self.line("}");
    }

    pub fn doc(&mut self, description: &str, tags: &[String]) {
        let description = description.trim();
        if description.is_empty() && tags.is_empty() {
            return;
        }
        self.line("/**");
        for line in description.lines() {
            self.doc_line(line, false);
        }
        if !description.is_empty() && !tags.is_empty() {
            self.line(" *");
        }
        for tag in tags {
            self.doc_line(tag, true);
        }
        self.line(" */");
    }

    fn doc_line(&mut self, text: &str, tag: bool) {
        let text = text.trim_end().replace("*/", "* /");
        if text.is_empty() {
            self.line(" *");
            return;
        }
        let max_width = 116 - 4 * self.indent;
        if text.chars().count() <= max_width {
            self.line(format_args!(" * {text}"));
            return;
        }
        let leading = text.len() - text.trim_start().len();
        let initial = " ".repeat(leading);
        let mut line = initial.clone();
        let mut width = leading;
        for word in text.split_whitespace() {
            let word_width = word.chars().count();
            if width > leading && width + word_width + 1 > max_width {
                self.line(format_args!(" * {line}"));
                line = if tag { "   ".into() } else { initial.clone() };
                width = line.len();
            } else if width > leading {
                line.push(' ');
                width += 1;
            }
            line.push_str(word);
            width += word_width;
        }
        self.line(format_args!(" * {line}"));
    }

    /// Writes a call on one line when it fits, or one argument per line.
    pub fn call(&mut self, prefix: &str, args: &[&str], suffix: &str) {
        let args_width = args.iter().map(|arg| arg.chars().count()).sum::<usize>() + 2 * args.len().saturating_sub(1);
        if self.indent * 4 + prefix.len() + args_width + suffix.len() + 2 <= 120 {
            self.line(format_args!("{prefix}({}){suffix}", args.join(", ")));
            return;
        }
        self.line(format_args!("{prefix}("));
        self.indent(|out| {
            for arg in args {
                out.line(format_args!("{arg},"));
            }
        });
        self.line(format_args!("){suffix}"));
    }

    pub fn finish(self) -> PackageFile {
        let mut source = preamble(self.namespace, self.class.module);
        let imports = self
            .imports
            .iter()
            .map(|class| format!("{}\\{}", qualified(self.namespace, class.module), class.name))
            .collect::<BTreeSet<_>>();
        for import in imports {
            writeln!(source, "use {import};").unwrap();
        }
        if !self.imports.is_empty() {
            source.push('\n');
        }
        source.push_str(&self.body);
        PackageFile {
            path: path(self.class.module, &self.class.name),
            source,
        }
    }
}

pub(super) fn path(module: &str, name: &str) -> String {
    if module.is_empty() {
        format!("src/{name}.php")
    } else {
        format!("src/{module}/{name}.php")
    }
}

pub(super) fn preamble(namespace: &str, module: &str) -> String {
    let namespace = qualified(namespace, module);
    format!(
        "<?php\n\ndeclare(strict_types=1);\n\n// Code generated by forge. DO NOT EDIT.\n\nnamespace {namespace};\n\n"
    )
}

fn qualified(namespace: &str, module: &str) -> String {
    if module.is_empty() {
        namespace.to_owned()
    } else {
        format!("{namespace}\\{module}")
    }
}

/// A PHP string literal, escaping interpolation and control bytes when needed.
pub(super) fn literal(value: &str) -> String {
    if !value.chars().any(|c| c.is_ascii_control()) {
        return format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"));
    }
    let mut result = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' | '"' | '$' => {
                result.push('\\');
                result.push(c);
            }
            c if c.is_ascii_control() => write!(result, "\\x{:02x}", c as u32).unwrap(),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}
